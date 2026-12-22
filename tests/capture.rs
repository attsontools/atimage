mod support;

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use image::{DynamicImage, ImageFormat};
use serde_json::json;

use atimage::imaging::capture::{CaptureBackend, CaptureBackendError, CaptureMonitor};
use atimage::imaging::clipboard::{ClipboardImage, ClipboardWriter};
use atimage::imaging::ocr::{
    OcrCommand, OcrEngine, OcrProcessOutput, OcrProcessStatus, OcrRunner, OcrRuntime,
};
use atimage::imaging::windows::RawWindow;
use atimage::models::ImageMime;
use atimage::service::ImageService;
use atimage::ImageError;
use support::FakeSelections;

struct FakeCapture {
    monitors: Vec<CaptureMonitor>,
    bytes: Vec<u8>,
    windows: Vec<RawWindow>,
    calls: Mutex<Vec<&'static str>>,
    error: Option<CaptureBackendError>,
}

struct SuccessfulOcr;

impl OcrRunner for SuccessfulOcr {
    fn run(&self, _command: OcrCommand) -> Result<OcrProcessOutput, ImageError> {
        Ok(OcrProcessOutput {
            status: OcrProcessStatus::Success,
            stdout: b"captured text".to_vec(),
            stderr: Vec::new(),
        })
    }
}

impl CaptureBackend for FakeCapture {
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        self.calls.lock().unwrap().push("settle");
        Ok(())
    }

    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        self.calls.lock().unwrap().push("monitors");
        Ok(self.monitors.clone())
    }

    fn capture_monitor(&self, _monitor: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        self.calls.lock().unwrap().push("capture");
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        Ok(self.bytes.clone())
    }

    fn windows(&self, _scale_factor: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        self.calls.lock().unwrap().push("windows");
        Ok(self.windows.clone())
    }
}

struct PermissionCapture {
    allowed: std::sync::atomic::AtomicBool,
    backend: FakeCapture,
}

impl CaptureBackend for PermissionCapture {
    fn ensure_access(&self) -> Result<(), CaptureBackendError> {
        if self.allowed.load(std::sync::atomic::Ordering::SeqCst) {
            Ok(())
        } else {
            Err(CaptureBackendError::PermissionRequired)
        }
    }
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        self.backend.wait_for_overlay_hidden()
    }
    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        self.backend.monitors()
    }
    fn capture_monitor(&self, monitor: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        self.backend.capture_monitor(monitor)
    }
    fn windows(&self, scale: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        self.backend.windows(scale)
    }
}

#[test]
fn denied_permission_short_circuits_capture_and_allows_retry_after_grant() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Arc::new(PermissionCapture {
        allowed: std::sync::atomic::AtomicBool::new(false),
        backend: FakeCapture {
            monitors: vec![monitor("primary", true)],
            bytes: png_bytes(),
            windows: Vec::new(),
            calls: Mutex::new(Vec::new()),
            error: None,
        },
    });
    let service = build_service(
        directory.path(),
        capture.clone(),
        Arc::new(FakeClipboard::default()),
    );
    let error = service
        .request_at("image.capture.prepare", json!({"mode":"screenshot"}), 1_000)
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_CAPTURE_PERMISSION_REQUIRED");
    assert!(capture.backend.calls.lock().unwrap().is_empty());
    assert_eq!(
        service.take_events().unwrap(),
        vec![json!({
            "type":"image.capture.failed", "code":"IMAGE_CAPTURE_PERMISSION_REQUIRED", "message":error.message
        })]
    );
    assert!(!error.message.contains(directory.path().to_str().unwrap()));
    capture
        .allowed
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(!prepare(&service, 2_000).is_empty());
    assert_eq!(
        capture.backend.calls.lock().unwrap().as_slice(),
        ["settle", "monitors", "capture", "windows"]
    );
}

#[derive(Default)]
struct FakeClipboard {
    images: Mutex<Vec<ClipboardImage>>,
}

impl ClipboardWriter for FakeClipboard {
    fn write(&self, image: ClipboardImage) -> Result<(), ImageError> {
        self.images.lock().unwrap().push(image);
        Ok(())
    }
}

#[test]
fn prepares_a_primary_fallback_capture_with_logical_geometry_and_windows() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Arc::new(FakeCapture {
        monitors: vec![monitor("first", false)],
        bytes: png_bytes(),
        windows: vec![RawWindow {
            owner: "Editor".into(),
            title: "Document".into(),
            x: 200.0,
            y: 100.0,
            width: 1_000.0,
            height: 700.0,
            layer: 0,
            alpha: 1.0,
            minimized: false,
        }],
        calls: Mutex::new(Vec::new()),
        error: None,
    });
    let service = build_service(
        directory.path(),
        capture.clone(),
        Arc::new(FakeClipboard::default()),
    );

    let capabilities = service
        .request_at("image.capture.capabilities", json!({}), 900)
        .unwrap();
    assert_eq!(capabilities, json!({ "screenshot": true, "ocr": false }));

    let response = service
        .request_at(
            "image.capture.prepare",
            json!({ "mode": "screenshot" }),
            1_000,
        )
        .unwrap();

    assert_eq!(
        capture.calls.lock().unwrap().as_slice(),
        ["settle", "monitors", "capture", "windows"]
    );
    assert_eq!(response["mime"], "image/png");
    assert_eq!(response["width"], 4);
    assert_eq!(response["height"], 3);
    assert_eq!(response["screenWidth"], 800.0);
    assert_eq!(response["screenHeight"], 500.0);
    assert_eq!(response["usableHeight"], 450.0);
    assert_eq!(response["scaleFactor"], 2.0);
    assert_eq!(response["windows"][0]["width"], 500.0);
    assert!(response["resourceId"].as_str().is_some());
    let encoded = serde_json::to_string(&response).unwrap();
    assert!(!encoded.contains(directory.path().to_str().unwrap()));
}

#[test]
fn replaces_capture_resources_and_uses_only_tracked_pngs_for_commit_and_pin() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Arc::new(FakeCapture {
        monitors: vec![monitor("primary", true)],
        bytes: png_bytes(),
        windows: Vec::new(),
        calls: Mutex::new(Vec::new()),
        error: None,
    });
    let clipboard = Arc::new(FakeClipboard::default());
    let service = build_service(directory.path(), capture, clipboard.clone());

    let first = prepare(&service, 1_000);
    let second = prepare(&service, 2_000);
    let events = service.take_events().unwrap();
    assert!(events.iter().any(|event| {
        event["type"] == "image.resource.release" && event["resourceId"] == first
    }));

    let committed = service
        .request_at(
            "image.capture.commit",
            json!({ "resourceId": second }),
            2_100,
        )
        .unwrap();
    assert_eq!(committed["resourceId"], second);
    assert_eq!(clipboard.images.lock().unwrap()[0].width, 4);
    assert_eq!(clipboard.images.lock().unwrap()[0].height, 3);

    service
        .request_at("image.capture.pin", json!({ "resourceId": second }), 2_200)
        .unwrap();
    let events = service.take_events().unwrap();
    let open = events
        .iter()
        .find(|event| event["type"] == "host.ui.open")
        .unwrap();
    assert_eq!(open["windowId"], "pin");
    assert_eq!(open["payload"]["resourceId"], second);
    assert!(!serde_json::to_string(open)
        .unwrap()
        .contains(directory.path().to_str().unwrap()));

    let error = service
        .request_at(
            "image.clipboard.copy",
            json!({ "resourceId": "not-tracked" }),
            2_300,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RESOURCE_NOT_FOUND");

    let jpeg_path = service.resources().resource_root().join("tracked.jpg");
    std::fs::write(&jpeg_path, encoded_image(ImageFormat::Jpeg)).unwrap();
    let jpeg = service
        .resources()
        .register_with_dimensions(
            &jpeg_path,
            ImageMime::Jpeg,
            4,
            3,
            2_300,
            std::time::Duration::from_secs(60),
        )
        .unwrap();
    let error = service
        .request_at(
            "image.capture.commit",
            json!({ "resourceId": jpeg.resource_id }),
            2_400,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_CAPTURE_FORMAT_UNSUPPORTED");
    assert_eq!(clipboard.images.lock().unwrap().len(), 1);
}

#[test]
fn expired_capture_cleanup_failure_does_not_half_commit_the_next_prepare() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Arc::new(FakeCapture {
        monitors: vec![monitor("primary", true)],
        bytes: png_bytes(),
        windows: Vec::new(),
        calls: Mutex::new(Vec::new()),
        error: None,
    });
    let service = build_service(
        directory.path(),
        capture,
        Arc::new(FakeClipboard::default()),
    );
    let first = prepare(&service, 1_000);
    let first_path = std::fs::read_dir(service.resources().resource_root())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::remove_file(&first_path).unwrap();
    std::fs::create_dir(&first_path).unwrap();

    let second = prepare(&service, 3_602_001);

    assert_ne!(second, first);
    assert!(service
        .request_at(
            "image.capture.commit",
            json!({ "resourceId": second }),
            3_602_002,
        )
        .is_ok());
}

#[test]
fn maps_capture_cancellation_and_backend_details_to_bounded_public_errors() {
    let directory = tempfile::tempdir().unwrap();
    let capture = Arc::new(FakeCapture {
        monitors: vec![monitor("primary", true)],
        bytes: Vec::new(),
        windows: Vec::new(),
        calls: Mutex::new(Vec::new()),
        error: Some(CaptureBackendError::Failed(
            "failed at /Users/private/Desktop".into(),
        )),
    });
    let service = build_service(
        directory.path(),
        capture,
        Arc::new(FakeClipboard::default()),
    );

    let error = service
        .request_at(
            "image.capture.prepare",
            json!({ "mode": "screenshot" }),
            1_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_CAPTURE_FAILED");
    assert!(!error.message.contains("/Users/"));
    let events = service.take_events().unwrap();
    assert_eq!(events[0]["type"], "image.capture.failed");
    assert_eq!(events[0]["code"], "IMAGE_CAPTURE_FAILED");
    assert!(!serde_json::to_string(&events).unwrap().contains("/Users/"));

    let cancelled = Arc::new(FakeCapture {
        monitors: vec![monitor("primary", true)],
        bytes: Vec::new(),
        windows: Vec::new(),
        calls: Mutex::new(Vec::new()),
        error: Some(CaptureBackendError::Cancelled),
    });
    let service = build_service(
        directory.path(),
        cancelled,
        Arc::new(FakeClipboard::default()),
    );
    let error = service
        .request_at(
            "image.capture.prepare",
            json!({ "mode": "screenshot" }),
            2_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_CAPTURE_CANCELLED");
}

#[test]
fn runs_capture_ocr_only_against_a_tracked_resource() {
    let directory = tempfile::tempdir().unwrap();
    let runtime_root = directory.path().join("runtime");
    let tessdata = runtime_root.join("tessdata");
    std::fs::create_dir_all(&tessdata).unwrap();
    let program = runtime_root.join("tesseract");
    std::fs::write(&program, b"runtime").unwrap();
    let capture = Arc::new(FakeCapture {
        monitors: vec![monitor("primary", true)],
        bytes: png_bytes(),
        windows: Vec::new(),
        calls: Mutex::new(Vec::new()),
        error: None,
    });
    let service = ImageService::with_capture_and_ocr_dependencies(
        directory.path().join("service"),
        "generation-1",
        Arc::new(FakeSelections::default()),
        capture,
        Arc::new(FakeClipboard::default()),
        OcrEngine::new(
            OcrRuntime::new(&runtime_root, &program, Some(&tessdata)).unwrap(),
            Arc::new(SuccessfulOcr),
        ),
    )
    .unwrap();
    let resource_id = prepare(&service, 1_000);

    let capabilities = service
        .request_at("image.capture.capabilities", json!({}), 1_050)
        .unwrap();
    assert_eq!(capabilities, json!({ "screenshot": true, "ocr": true }));

    let response = service
        .request_at(
            "image.capture.ocr",
            json!({ "resourceId": resource_id }),
            1_100,
        )
        .unwrap();
    assert_eq!(response, json!({ "text": "captured text" }));

    let error = service
        .request_at(
            "image.capture.ocr",
            json!({ "resourceId": "/Users/private/capture.png" }),
            1_200,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RESOURCE_NOT_FOUND");
    assert!(!error.message.contains("/Users/"));
}

fn build_service(
    root: &std::path::Path,
    capture: Arc<dyn CaptureBackend>,
    clipboard: Arc<dyn ClipboardWriter>,
) -> ImageService {
    ImageService::with_capture_dependencies(
        root.join("service"),
        "generation-1",
        Arc::new(FakeSelections::default()),
        capture,
        clipboard,
    )
    .unwrap()
}

fn prepare(service: &ImageService, now_ms: u64) -> String {
    service
        .request_at(
            "image.capture.prepare",
            json!({ "mode": "screenshot" }),
            now_ms,
        )
        .unwrap()["resourceId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn monitor(id: &str, primary: bool) -> CaptureMonitor {
    CaptureMonitor {
        id: id.into(),
        primary,
        x: 0,
        y: 0,
        width: 1_600,
        height: 1_000,
        work_area_height: 900,
        scale_factor: 2.0,
        covers_system_ui: false,
    }
}

fn png_bytes() -> Vec<u8> {
    encoded_image(ImageFormat::Png)
}

fn encoded_image(format: ImageFormat) -> Vec<u8> {
    let image = DynamicImage::new_rgba8(4, 3);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, format).unwrap();
    output.into_inner()
}
