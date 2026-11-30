mod support;

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use serde_json::json;

use atimage::models::ResourceMime;
use atimage::protocol::{RecordingOptions, RecordingSource};
use atimage::recording::native::{
    NativePreparedSource, NativeRecordingBackend, NativeRecordingCapabilities,
    NativeRecordingTerminalHandler, PipelinePlan,
};
use atimage::service::ImageService;
use atimage::ImageError;
use support::FakeSelections;

#[test]
fn runs_native_lifecycle_and_replays_the_persisted_completion() {
    let directory = tempfile::tempdir().unwrap();
    let selections = Arc::new(FakeSelections::default());
    let backend = Arc::new(FakeNativeBackend::available());
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        selections,
        backend.clone(),
    )
    .unwrap();

    assert_eq!(
        service
            .request_at("image.recording.capabilities", json!({}), 900)
            .unwrap(),
        json!({
            "supported": true,
            "systemAudioSupported": false,
            "microphoneSupported": false,
            "windowSupported": false
        })
    );
    let prepared = prepare(&service, 1_000);
    let session_id = prepared["sessionId"].as_str().unwrap();
    assert_eq!(prepared["sourceLabel"], "Wayland display");
    assert_eq!(prepared["sourceWidth"], 1_920);
    assert_eq!(prepared["sourceHeight"], 1_080);
    assert_eq!(prepared["preview"]["mime"], "image/png");
    assert!(prepared["preview"]["resourceId"].as_str().is_some());

    service
        .request_at(
            "image.recording.start",
            json!({
                "sessionId": session_id,
                "region": { "x": 100, "y": 50, "width": 1280, "height": 720 },
                "resolution": "720",
                "frameRate": 120
            }),
            1_100,
        )
        .unwrap();
    service
        .request_at(
            "image.recording.pause",
            json!({ "sessionId": session_id }),
            1_200,
        )
        .unwrap();
    service
        .request_at(
            "image.recording.resume",
            json!({ "sessionId": session_id }),
            1_300,
        )
        .unwrap();
    let completed = service
        .request_at(
            "image.recording.stop",
            json!({ "sessionId": session_id }),
            2_000,
        )
        .unwrap();
    assert_eq!(completed["mime"], "video/webm");
    assert_eq!(completed["byteLength"], 16);
    let resource_id = completed["resourceId"].as_str().unwrap();

    assert_eq!(
        backend.calls.lock().unwrap().as_slice(),
        ["prepare", "start", "pause", "resume", "stop"]
    );
    let plan = backend.plan.lock().unwrap().clone().unwrap();
    assert_eq!(plan.frame_rate, 60);
    assert_eq!((plan.target_width, plan.target_height), (1_280, 720));

    let events = service.take_events().unwrap();
    let completed_event = events
        .iter()
        .find(|event| event["type"] == "image.recording.completed")
        .unwrap();
    assert_eq!(completed_event["resourceId"], resource_id);

    service.emit_handshake_events().unwrap();
    let replay = service.take_events().unwrap();
    assert!(replay.iter().any(|event| {
        event["type"] == "image.recording.completed" && event["resourceId"] == resource_id
    }));
}

#[test]
fn saves_once_with_a_consumed_target_and_discards_only_tracked_resources() {
    let directory = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let target = output.path().join("recording.webm");
    let selections = Arc::new(FakeSelections::default());
    selections.add_save_target("save-1", target.clone(), "recording.webm");
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        selections.clone(),
        Arc::new(FakeNativeBackend::available()),
    )
    .unwrap();
    let session_id = prepare(&service, 1_000)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    start(&service, &session_id);
    let completed = service
        .request_at(
            "image.recording.stop",
            json!({ "sessionId": session_id }),
            2_000,
        )
        .unwrap();
    let resource_id = completed["resourceId"].as_str().unwrap();

    let saved = service
        .request_at(
            "image.recording.save",
            json!({ "resourceId": resource_id, "outputToken": "save-1" }),
            2_100,
        )
        .unwrap();
    assert_eq!(saved, json!({ "name": "recording.webm", "byteLength": 16 }));
    assert_eq!(std::fs::read(&target).unwrap(), webm_bytes());
    let error = service
        .request_at(
            "image.recording.save",
            json!({ "resourceId": resource_id, "outputToken": "save-1" }),
            2_200,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SELECTION_INVALID");

    service
        .request_at(
            "image.recording.discard",
            json!({ "resourceId": resource_id }),
            2_300,
        )
        .unwrap();
    assert_eq!(
        service
            .resources()
            .resolve_current(&resource_id.into(), 2_400)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_NOT_FOUND"
    );
    let error = service
        .request_at(
            "image.recording.discard",
            json!({ "resourceId": "untracked" }),
            2_500,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RESOURCE_NOT_FOUND");

    let image_path = service
        .resources()
        .resource_root()
        .join("not-recording.png");
    std::fs::write(&image_path, png_bytes()).unwrap();
    let image = service
        .resources()
        .register(
            &image_path,
            ResourceMime::Png,
            2_600,
            std::time::Duration::from_secs(60),
        )
        .unwrap();
    let image_target = output.path().join("not-recording.png");
    selections.add_save_target("image-save", image_target.clone(), "not-recording.png");
    let error = service
        .request_at(
            "image.recording.save",
            json!({ "resourceId": image.resource_id, "outputToken": "image-save" }),
            2_700,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_RESOURCE_INVALID");
    assert!(!image_target.exists());
}

#[test]
fn cleans_failed_cancelled_and_shutdown_native_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let failing = Arc::new(FakeNativeBackend {
        fail_start: std::sync::atomic::AtomicBool::new(true),
        ..FakeNativeBackend::available()
    });
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        failing.clone(),
    )
    .unwrap();
    let session_id = prepare(&service, 1_000)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let error = service
        .request_at(
            "image.recording.start",
            json!({
                "sessionId": session_id,
                "region": { "x": 0, "y": 0, "width": 1280, "height": 720 },
                "resolution": "720",
                "frameRate": 30
            }),
            1_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    assert!(service.take_events().unwrap().iter().any(|event| {
        event["type"] == "image.recording.error"
            && event["code"] == "IMAGE_RECORDING_BACKEND_FAILED"
    }));

    failing
        .fail_start
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let prepared = prepare(&service, 1_200);
    let session_id = prepared["sessionId"].as_str().unwrap();
    let error = service
        .request_at(
            "image.recording.prepare",
            json!({
                "source": "region",
                "options": { "resolution": "720", "frameRate": 30, "systemAudio": false, "microphone": false }
            }),
            1_300,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_ACTIVE");
    service
        .request_at(
            "image.recording.cancel",
            json!({ "sessionId": session_id }),
            1_400,
        )
        .unwrap();
    service
        .request_at(
            "image.recording.cancel",
            json!({ "sessionId": session_id }),
            1_500,
        )
        .unwrap();

    let session_id = prepare(&service, 1_600)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    service.shutdown_recording().unwrap();
    assert!(failing.calls.lock().unwrap().contains(&"cancel"));
    let error = service
        .request_at(
            "image.recording.start",
            json!({
                "sessionId": session_id,
                "region": { "x": 0, "y": 0, "width": 1280, "height": 720 },
                "resolution": "720",
                "frameRate": 30
            }),
            1_700,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_STATE_INVALID");
}

#[test]
fn finalizes_invalid_backend_output_as_a_recoverable_terminal_error() {
    let directory = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeNativeBackend {
        invalid_output: std::sync::atomic::AtomicBool::new(true),
        ..FakeNativeBackend::available()
    });
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        backend,
    )
    .unwrap();
    let session_id = prepare(&service, 1_000)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    start(&service, &session_id);

    let error = service
        .request_at(
            "image.recording.stop",
            json!({ "sessionId": session_id }),
            2_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    let events = service.take_events().unwrap();
    assert!(events.iter().any(|event| {
        event["type"] == "image.recording.error"
            && event["code"] == "IMAGE_RECORDING_BACKEND_FAILED"
    }));
    assert!(prepare(&service, 2_100)["sessionId"].as_str().is_some());
}

#[test]
fn releases_the_backend_when_prepared_preview_validation_fails() {
    let directory = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeNativeBackend {
        invalid_preview: std::sync::atomic::AtomicBool::new(true),
        ..FakeNativeBackend::available()
    });
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        backend.clone(),
    )
    .unwrap();

    let error = service
        .request_at(
            "image.recording.prepare",
            json!({
                "source": "region",
                "options": { "resolution": "720", "frameRate": 30, "systemAudio": false, "microphone": false }
            }),
            1_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    assert_eq!(
        backend.calls.lock().unwrap().as_slice(),
        ["prepare", "cancel"]
    );

    backend
        .invalid_preview
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(prepare(&service, 1_100)["sessionId"].as_str().is_some());
}

#[test]
fn prevents_native_and_media_recorder_sessions_from_overlapping() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        Arc::new(FakeNativeBackend::available()),
    )
    .unwrap();
    let chunk_session = service
        .request_at(
            "image.recording.file.begin",
            json!({ "mime": "video/webm", "extension": "webm" }),
            1_000,
        )
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string();

    let error = service
        .request_at(
            "image.recording.prepare",
            json!({
                "source": "region",
                "options": { "resolution": "720", "frameRate": 30, "systemAudio": false, "microphone": false }
            }),
            1_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_ACTIVE");
    service
        .request_at(
            "image.recording.file.cancel",
            json!({ "sessionId": chunk_session }),
            1_200,
        )
        .unwrap();

    let native_session = prepare(&service, 1_300)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let error = service
        .request_at(
            "image.recording.file.begin",
            json!({ "mime": "video/webm", "extension": "webm" }),
            1_400,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_ACTIVE");
    service
        .request_at(
            "image.recording.cancel",
            json!({ "sessionId": native_session }),
            1_500,
        )
        .unwrap();
}

#[test]
fn terminalizes_pause_and_cancel_backend_failures_without_stale_state() {
    let directory = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeNativeBackend {
        fail_pause: std::sync::atomic::AtomicBool::new(true),
        ..FakeNativeBackend::available()
    });
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        backend.clone(),
    )
    .unwrap();
    let session_id = prepare(&service, 1_000)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    start(&service, &session_id);
    let error = service
        .request_at(
            "image.recording.pause",
            json!({ "sessionId": session_id }),
            1_200,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    assert!(backend.calls.lock().unwrap().contains(&"cancel"));
    backend
        .fail_pause
        .store(false, std::sync::atomic::Ordering::SeqCst);

    let session_id = prepare(&service, 1_300)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    backend
        .fail_cancel
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let error = service
        .request_at(
            "image.recording.cancel",
            json!({ "sessionId": session_id }),
            1_400,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    backend
        .fail_cancel
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(prepare(&service, 1_500)["sessionId"].as_str().is_some());
}

#[test]
fn terminalizes_stop_backend_failures_and_cancels_the_backend() {
    let directory = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeNativeBackend {
        fail_stop: std::sync::atomic::AtomicBool::new(true),
        ..FakeNativeBackend::available()
    });
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        backend.clone(),
    )
    .unwrap();
    let session_id = prepare(&service, 1_000)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    start(&service, &session_id);

    let error = service
        .request_at(
            "image.recording.stop",
            json!({ "sessionId": session_id }),
            1_200,
        )
        .unwrap_err();

    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    assert_eq!(
        backend.calls.lock().unwrap().as_slice(),
        ["prepare", "start", "stop", "cancel"]
    );
    backend
        .fail_stop
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(prepare(&service, 1_300)["sessionId"].as_str().is_some());
}

#[test]
fn shutdown_serializes_with_inflight_recording_and_rejects_new_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let (entered_tx, entered_rx) = mpsc::sync_channel(0);
    let (release_tx, release_rx) = mpsc::sync_channel(0);
    let backend = Arc::new(FakeNativeBackend {
        prepare_block: Some(Arc::new(PrepareBlock {
            entered: Mutex::new(Some(entered_tx)),
            release: Mutex::new(release_rx),
        })),
        ..FakeNativeBackend::available()
    });
    let service = Arc::new(
        ImageService::with_recording_dependencies(
            directory.path(),
            "generation-1",
            Arc::new(FakeSelections::default()),
            backend,
        )
        .unwrap(),
    );

    let preparing = {
        let service = service.clone();
        std::thread::spawn(move || {
            service.request_at(
                "image.recording.prepare",
                json!({
                    "source": "region",
                    "options": { "resolution": "720", "frameRate": 30, "systemAudio": false, "microphone": false }
                }),
                1_000,
            )
        })
    };
    entered_rx.recv().unwrap();
    let shutting_down = {
        let service = service.clone();
        std::thread::spawn(move || service.shutdown_recording())
    };
    release_tx.send(()).unwrap();

    preparing.join().unwrap().unwrap();
    shutting_down.join().unwrap().unwrap();
    let error = service
        .request_at(
            "image.recording.file.begin",
            json!({ "mime": "video/webm", "extension": "webm" }),
            1_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_STATE_INVALID");
}

#[test]
fn terminalizes_spontaneous_backend_failure_and_allows_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeNativeBackend::available());
    let service = ImageService::with_recording_dependencies(
        directory.path(),
        "generation-1",
        Arc::new(FakeSelections::default()),
        backend.clone(),
    )
    .unwrap();
    let session_id = prepare(&service, 1_000)["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    start(&service, &session_id);

    backend.fail_spontaneously(&session_id);

    assert!(service.take_events().unwrap().iter().any(|event| {
        event["type"] == "image.recording.error"
            && event["sessionId"] == session_id
            && event["code"] == "IMAGE_RECORDING_BACKEND_FAILED"
    }));
    assert!(prepare(&service, 1_200)["sessionId"].as_str().is_some());
}

struct PrepareBlock {
    entered: Mutex<Option<mpsc::SyncSender<()>>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct FakeNativeBackend {
    calls: Mutex<Vec<&'static str>>,
    plan: Mutex<Option<PipelinePlan>>,
    output: Mutex<Option<PathBuf>>,
    fail_start: std::sync::atomic::AtomicBool,
    invalid_output: std::sync::atomic::AtomicBool,
    invalid_preview: std::sync::atomic::AtomicBool,
    fail_pause: std::sync::atomic::AtomicBool,
    fail_stop: std::sync::atomic::AtomicBool,
    fail_cancel: std::sync::atomic::AtomicBool,
    prepare_block: Option<Arc<PrepareBlock>>,
    terminal_handler: Mutex<Option<NativeRecordingTerminalHandler>>,
}

impl FakeNativeBackend {
    fn available() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            plan: Mutex::new(None),
            output: Mutex::new(None),
            fail_start: std::sync::atomic::AtomicBool::new(false),
            invalid_output: std::sync::atomic::AtomicBool::new(false),
            invalid_preview: std::sync::atomic::AtomicBool::new(false),
            fail_pause: std::sync::atomic::AtomicBool::new(false),
            fail_stop: std::sync::atomic::AtomicBool::new(false),
            fail_cancel: std::sync::atomic::AtomicBool::new(false),
            prepare_block: None,
            terminal_handler: Mutex::new(None),
        }
    }

    fn fail_spontaneously(&self, session_id: &str) {
        let handler = self.terminal_handler.lock().unwrap().clone().unwrap();
        handler(
            session_id.to_string(),
            ImageError::new("IMAGE_RECORDING_BACKEND_FAILED", "Recording backend failed"),
        );
    }
}

impl NativeRecordingBackend for FakeNativeBackend {
    fn set_terminal_handler(&self, handler: NativeRecordingTerminalHandler) {
        *self.terminal_handler.lock().unwrap() = Some(handler);
    }

    fn capabilities(&self) -> NativeRecordingCapabilities {
        NativeRecordingCapabilities {
            supported: true,
            system_audio_supported: false,
            microphone_supported: false,
            window_supported: false,
        }
    }

    fn prepare(
        &self,
        _source: RecordingSource,
        _options: &RecordingOptions,
    ) -> Result<NativePreparedSource, ImageError> {
        self.calls.lock().unwrap().push("prepare");
        if let Some(block) = &self.prepare_block {
            block
                .entered
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .send(())
                .unwrap();
            block.release.lock().unwrap().recv().unwrap();
        }
        let preview_png = if self
            .invalid_preview
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            b"invalid".to_vec()
        } else {
            png_bytes()
        };
        Ok(NativePreparedSource {
            source_label: "Wayland display".to_string(),
            source_width: 1_920,
            source_height: 1_080,
            preview_png,
        })
    }

    fn start(
        &self,
        _session_id: &str,
        plan: &PipelinePlan,
        output: &Path,
    ) -> Result<(), ImageError> {
        self.calls.lock().unwrap().push("start");
        if self.fail_start.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ImageError::new(
                "IMAGE_RECORDING_BACKEND_FAILED",
                "Recording could not be started",
            ));
        }
        *self.plan.lock().unwrap() = Some(plan.clone());
        *self.output.lock().unwrap() = Some(output.to_path_buf());
        Ok(())
    }

    fn pause(&self, _session_id: &str) -> Result<(), ImageError> {
        self.calls.lock().unwrap().push("pause");
        if self.fail_pause.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ImageError::new(
                "IMAGE_RECORDING_BACKEND_FAILED",
                "Recording could not be paused",
            ));
        }
        Ok(())
    }

    fn resume(&self, _session_id: &str) -> Result<(), ImageError> {
        self.calls.lock().unwrap().push("resume");
        Ok(())
    }

    fn stop(&self, _session_id: &str) -> Result<(), ImageError> {
        self.calls.lock().unwrap().push("stop");
        if self.fail_stop.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ImageError::new(
                "IMAGE_RECORDING_BACKEND_FAILED",
                "Recording could not be stopped",
            ));
        }
        let contents = if self
            .invalid_output
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            b"invalid".as_slice()
        } else {
            webm_bytes()
        };
        std::fs::write(self.output.lock().unwrap().take().unwrap(), contents).unwrap();
        Ok(())
    }

    fn cancel(&self, _session_id: &str) -> Result<(), ImageError> {
        self.calls.lock().unwrap().push("cancel");
        if self.fail_cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ImageError::new(
                "IMAGE_RECORDING_BACKEND_FAILED",
                "Recording could not be cancelled",
            ));
        }
        Ok(())
    }
}

fn prepare(service: &ImageService, now_ms: u64) -> serde_json::Value {
    service
        .request_at(
            "image.recording.prepare",
            json!({
                "source": "region",
                "options": { "resolution": "720", "frameRate": 30, "systemAudio": false, "microphone": false }
            }),
            now_ms,
        )
        .unwrap()
}

fn start(service: &ImageService, session_id: &str) {
    service
        .request_at(
            "image.recording.start",
            json!({
                "sessionId": session_id,
                "region": { "x": 0, "y": 0, "width": 1280, "height": 720 },
                "resolution": "720",
                "frameRate": 30
            }),
            1_100,
        )
        .unwrap();
}

fn png_bytes() -> Vec<u8> {
    let image = RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, 255]));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn webm_bytes() -> &'static [u8] {
    b"\x1a\x45\xdf\xa3atimage-webm"
}
