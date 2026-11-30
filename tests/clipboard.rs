mod support;

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use image::{DynamicImage, ImageFormat};
use serde_json::json;
use sha2::{Digest, Sha256};

use atimage::imaging::capture::{CaptureBackend, CaptureBackendError, CaptureMonitor};
use atimage::imaging::clipboard::{
    encode_linux_formats, replace_owner_with_retry, ClipboardImage, ClipboardWriter,
};
use atimage::imaging::windows::RawWindow;
use atimage::service::ImageService;
use atimage::ImageError;
use support::FakeSelections;

struct UnusedCapture;

impl CaptureBackend for UnusedCapture {
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        unreachable!()
    }

    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        unreachable!()
    }

    fn capture_monitor(&self, _monitor: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        unreachable!()
    }

    fn windows(&self, _scale_factor: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        unreachable!()
    }
}

struct FailingClipboard {
    calls: Mutex<usize>,
}

impl ClipboardWriter for FailingClipboard {
    fn write(&self, _image: ClipboardImage) -> Result<(), ImageError> {
        *self.calls.lock().unwrap() += 1;
        Err(ImageError::new(
            "PLATFORM_CLIPBOARD_FAILED",
            "helper failed at /Users/private/runtime",
        ))
    }
}

#[test]
fn encodes_rgba_pixels_as_a_transparent_png() {
    let image = ClipboardImage {
        width: 2,
        height: 1,
        rgba: vec![12, 34, 56, 0, 78, 90, 123, 255],
    };

    let bytes = image.encode_png().unwrap();
    let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
        .unwrap()
        .to_rgba8();

    assert_eq!((decoded.width(), decoded.height()), (2, 1));
    assert_eq!(decoded.into_raw(), image.rgba);
}

#[test]
fn maps_platform_failures_and_never_passes_arbitrary_paths_to_the_writer() {
    let directory = tempfile::tempdir().unwrap();
    let writer = Arc::new(FailingClipboard {
        calls: Mutex::new(0),
    });
    let service = ImageService::with_capture_dependencies(
        directory.path().join("service"),
        "generation-1",
        Arc::new(FakeSelections::default()),
        Arc::new(UnusedCapture),
        writer.clone(),
    )
    .unwrap();
    let resource_id = upload(&service, &png_bytes());

    let error = service
        .request_at(
            "image.clipboard.copy",
            json!({ "resourceId": resource_id }),
            2_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_CLIPBOARD_FAILED");
    assert!(!error.message.contains("/Users/"));
    assert_eq!(*writer.calls.lock().unwrap(), 1);

    let error = service
        .request_at(
            "image.clipboard.copy",
            json!({ "resourceId": "/Users/private/image.png" }),
            2_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RESOURCE_NOT_FOUND");
    assert_eq!(*writer.calls.lock().unwrap(), 1);
}

#[test]
fn replaces_a_clipboard_owner_only_after_a_candidate_is_ready() {
    let mut owner = Some("previous");
    let mut attempts = 0;
    let mut stopped = Vec::new();

    replace_owner_with_retry(
        &mut owner,
        3,
        || {
            attempts += 1;
            if attempts < 2 {
                Err("candidate failed".to_string())
            } else {
                Ok("candidate")
            }
        },
        |owner| stopped.push(*owner),
        || {},
    )
    .unwrap();

    assert_eq!(attempts, 2);
    assert_eq!(owner, Some("candidate"));
    assert_eq!(stopped, vec!["previous"]);

    let mut owner = Some("stable");
    let error = replace_owner_with_retry(
        &mut owner,
        2,
        || Err::<&str, _>("still failed".to_string()),
        |_| panic!("the stable owner must not be stopped"),
        || {},
    )
    .unwrap_err();
    assert_eq!(error, "still failed");
    assert_eq!(owner, Some("stable"));
}

#[test]
fn encodes_wayland_png_and_opaque_fallback_formats() {
    let image = ClipboardImage {
        width: 1,
        height: 1,
        rgba: vec![12, 34, 56, 0],
    };

    let formats = encode_linux_formats(&image).unwrap();
    assert_eq!(
        formats.iter().map(|(mime, _)| *mime).collect::<Vec<_>>(),
        vec!["image/png", "image/bmp", "image/jpeg", "image/jpg"]
    );
    let png = image::load_from_memory_with_format(&formats[0].1, ImageFormat::Png)
        .unwrap()
        .to_rgba8();
    let bmp = image::load_from_memory_with_format(&formats[1].1, ImageFormat::Bmp)
        .unwrap()
        .to_rgb8();
    assert_eq!(png.get_pixel(0, 0).0, [12, 34, 56, 0]);
    assert_eq!(bmp.get_pixel(0, 0).0, [255, 255, 255]);
}

fn upload(service: &ImageService, bytes: &[u8]) -> String {
    let session_id = service
        .request_at(
            "image.blob.begin",
            json!({ "mime": "image/png", "byteLength": bytes.len() }),
            1_000,
        )
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    service
        .request_at(
            "image.blob.append",
            json!({ "sessionId": session_id, "sequence": 0, "base64": STANDARD.encode(bytes) }),
            1_100,
        )
        .unwrap();
    service
        .request_at(
            "image.blob.finish",
            json!({
                "sessionId": session_id,
                "byteLength": bytes.len(),
                "sha256": hex::encode(Sha256::digest(bytes))
            }),
            1_200,
        )
        .unwrap()["resourceId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn png_bytes() -> Vec<u8> {
    let image = DynamicImage::new_rgba8(2, 1);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png).unwrap();
    output.into_inner()
}
