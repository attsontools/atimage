use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use image::{DynamicImage, ImageFormat};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Cursor;

use atimage::service::ImageService;

const PNG_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

#[test]
fn completes_a_strict_blob_upload_and_registers_the_image_resource() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let bytes = STANDARD.decode(PNG_1X1).unwrap();
    let session_id = begin(&service, "image/png", bytes.len(), 1_000);

    let midpoint = bytes.len() / 2;
    append(&service, &session_id, 0, &bytes[..midpoint], 1_100).unwrap();
    append(&service, &session_id, 1, &bytes[midpoint..], 1_200).unwrap();
    let checksum = hex::encode(Sha256::digest(&bytes));
    let resource = service
        .request_at(
            "image.blob.finish",
            json!({
                "sessionId": session_id,
                "byteLength": bytes.len(),
                "sha256": checksum
            }),
            1_300,
        )
        .unwrap();

    assert_eq!(resource["mime"], "image/png");
    assert_eq!(resource["width"], 1);
    assert_eq!(resource["height"], 1);
    assert_eq!(resource["byteLength"], bytes.len());
    assert!(resource.get("path").is_none());
}

#[test]
fn rejects_out_of_order_oversized_and_stale_blob_chunks() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let session_id = begin(&service, "image/png", 16, 1_000);
    assert_eq!(
        append(&service, &session_id, 1, b"first", 1_100)
            .unwrap_err()
            .code,
        "IMAGE_BLOB_SEQUENCE_INVALID"
    );

    let large = vec![0_u8; 512 * 1024 + 1];
    assert_eq!(
        append(&service, &session_id, 0, &large, 1_200)
            .unwrap_err()
            .code,
        "IMAGE_BLOB_CHUNK_TOO_LARGE"
    );

    let stale = begin(&service, "image/png", 16, 2_000);
    assert_eq!(
        append(&service, &stale, 0, b"data", 2_000 + 5 * 60 * 1000 + 1)
            .unwrap_err()
            .code,
        "IMAGE_BLOB_STALE"
    );
}

#[test]
fn accepts_each_declared_image_mime_and_reports_decoded_dimensions() {
    let cases = [
        ("image/png", ImageFormat::Png),
        ("image/jpeg", ImageFormat::Jpeg),
        ("image/webp", ImageFormat::WebP),
    ];
    for (mime, format) in cases {
        let directory = tempfile::tempdir().unwrap();
        let service = ImageService::new(directory.path(), "generation-1").unwrap();
        let bytes = encoded_image(2, 3, format);
        let session_id = begin(&service, mime, bytes.len(), 1_000);
        append(&service, &session_id, 0, &bytes, 1_100).unwrap();
        let resource = finish(
            &service,
            &session_id,
            bytes.len(),
            hex::encode(Sha256::digest(&bytes)),
            1_200,
        )
        .unwrap();

        assert_eq!(resource["mime"], mime);
        assert_eq!(resource["width"], 2);
        assert_eq!(resource["height"], 3);
    }
}

#[test]
fn rejects_stale_finish_and_excessive_decoded_dimensions() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let bytes = STANDARD.decode(PNG_1X1).unwrap();
    let stale = begin(&service, "image/png", bytes.len(), 1_000);
    append(&service, &stale, 0, &bytes, 1_100).unwrap();
    assert_eq!(
        finish(
            &service,
            &stale,
            bytes.len(),
            hex::encode(Sha256::digest(&bytes)),
            1_100 + 5 * 60 * 1000 + 1,
        )
        .unwrap_err()
        .code,
        "IMAGE_BLOB_STALE"
    );

    let oversized = encoded_image(32_769, 1, ImageFormat::Png);
    let session_id = begin(&service, "image/png", oversized.len(), 2_000);
    append(&service, &session_id, 0, &oversized, 2_100).unwrap();
    assert_eq!(
        finish(
            &service,
            &session_id,
            oversized.len(),
            hex::encode(Sha256::digest(&oversized)),
            2_200,
        )
        .unwrap_err()
        .code,
        "IMAGE_BLOB_DIMENSIONS_INVALID"
    );
}

#[test]
fn rejects_length_checksum_and_content_mismatches_and_cleans_cancelled_uploads() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let bytes = STANDARD.decode(PNG_1X1).unwrap();

    let wrong_length = begin(&service, "image/png", bytes.len() + 1, 1_000);
    append(&service, &wrong_length, 0, &bytes, 1_100).unwrap();
    assert_eq!(
        finish(
            &service,
            &wrong_length,
            bytes.len() + 1,
            "0".repeat(64),
            1_200
        )
        .unwrap_err()
        .code,
        "IMAGE_BLOB_LENGTH_MISMATCH"
    );

    let wrong_hash = begin(&service, "image/png", bytes.len(), 2_000);
    append(&service, &wrong_hash, 0, &bytes, 2_100).unwrap();
    assert_eq!(
        finish(&service, &wrong_hash, bytes.len(), "0".repeat(64), 2_200)
            .unwrap_err()
            .code,
        "IMAGE_BLOB_CHECKSUM_MISMATCH"
    );

    let wrong_mime = begin(&service, "image/jpeg", bytes.len(), 3_000);
    append(&service, &wrong_mime, 0, &bytes, 3_100).unwrap();
    let checksum = hex::encode(Sha256::digest(&bytes));
    assert_eq!(
        finish(&service, &wrong_mime, bytes.len(), checksum, 3_200)
            .unwrap_err()
            .code,
        "IMAGE_BLOB_CONTENT_INVALID"
    );

    let cancelled = begin(&service, "image/png", bytes.len(), 4_000);
    service
        .request_at(
            "image.blob.cancel",
            json!({ "sessionId": cancelled }),
            4_100,
        )
        .unwrap();
    assert_eq!(
        append(&service, &cancelled, 0, &bytes, 4_200)
            .unwrap_err()
            .code,
        "IMAGE_BLOB_NOT_FOUND"
    );
}

#[test]
fn dispatches_implemented_and_pending_domain_methods_to_explicit_handlers() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let error = service
        .request_at(
            "image.compress",
            json!({ "inputTokens": ["input"], "outputToken": "output", "quality": 80 }),
            1_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SELECTION_INVALID");

    let capabilities = service
        .request_at("image.capture.capabilities", json!({}), 1_000)
        .unwrap();
    assert_eq!(capabilities, json!({ "screenshot": false, "ocr": false }));

    let recording_capabilities = service
        .request_at("image.recording.capabilities", json!({}), 1_000)
        .unwrap();
    assert_eq!(
        recording_capabilities,
        json!({
            "supported": false,
            "systemAudioSupported": true,
            "microphoneSupported": true,
            "windowSupported": true
        })
    );

    let error = service
        .request_at("image.unknown", json!({}), 1_000)
        .unwrap_err();
    assert_eq!(error.code, "NATIVE_SERVICE_METHOD_NOT_FOUND");
}

#[test]
fn routes_every_declared_method_without_falling_through_to_method_not_found() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let requests = [
        (
            "image.compress",
            json!({ "inputTokens": ["in"], "outputToken": "out", "quality": 80 }),
        ),
        (
            "image.convert",
            json!({ "inputTokens": ["in"], "outputToken": "out", "targetFormat": "png", "quality": 80 }),
        ),
        ("image.exif.read", json!({ "inputToken": "in" })),
        (
            "image.exif.strip",
            json!({ "inputToken": "in", "outputToken": "out" }),
        ),
        (
            "image.ocr.run",
            json!({ "inputToken": "in", "languages": "eng" }),
        ),
        ("image.file.preview", json!({ "inputToken": "in" })),
        (
            "image.output.write",
            json!({ "resourceId": "resource", "outputToken": "out" }),
        ),
        (
            "image.blob.begin",
            json!({ "mime": "image/png", "byteLength": 1 }),
        ),
        (
            "image.blob.append",
            json!({ "sessionId": "missing", "sequence": 0, "base64": "AA==" }),
        ),
        (
            "image.blob.finish",
            json!({ "sessionId": "missing", "byteLength": 1, "sha256": "0".repeat(64) }),
        ),
        ("image.blob.cancel", json!({ "sessionId": "missing" })),
        ("image.capture.capabilities", json!({})),
        ("image.capture.prepare", json!({ "mode": "screenshot" })),
        ("image.capture.commit", json!({ "resourceId": "resource" })),
        ("image.capture.ocr", json!({ "resourceId": "resource" })),
        ("image.capture.pin", json!({ "resourceId": "resource" })),
        ("image.clipboard.copy", json!({ "resourceId": "resource" })),
        ("image.capture.shortcut.get", json!({})),
        (
            "image.capture.shortcut.set",
            json!({ "shortcut": "CommandOrControl+Shift+A" }),
        ),
        ("image.recording.shortcut.get", json!({})),
        (
            "image.recording.shortcut.set",
            json!({ "shortcut": "CommandOrControl+Shift+R" }),
        ),
        ("image.recording.capabilities", json!({})),
        (
            "image.recording.prepare",
            json!({
                "source": "region",
                "options": { "resolution": "original", "frameRate": 30, "systemAudio": true, "microphone": false }
            }),
        ),
        (
            "image.recording.start",
            json!({
                "sessionId": "recording",
                "region": { "x": 0, "y": 0, "width": 100, "height": 100 },
                "resolution": "original",
                "frameRate": 30
            }),
        ),
        ("image.recording.pause", json!({ "sessionId": "recording" })),
        (
            "image.recording.resume",
            json!({ "sessionId": "recording" }),
        ),
        ("image.recording.stop", json!({ "sessionId": "recording" })),
        (
            "image.recording.cancel",
            json!({ "sessionId": "recording" }),
        ),
        (
            "image.recording.file.begin",
            json!({ "mime": "video/webm", "extension": "webm" }),
        ),
        (
            "image.recording.file.append",
            json!({ "sessionId": "recording", "sequence": 0, "base64": "AA==" }),
        ),
        (
            "image.recording.file.finish",
            json!({
                "sessionId": "recording",
                "extension": "webm",
                "byteLength": 1,
                "sha256": "0".repeat(64)
            }),
        ),
        (
            "image.recording.file.cancel",
            json!({ "sessionId": "recording" }),
        ),
        (
            "image.recording.save",
            json!({ "resourceId": "resource", "outputToken": "out" }),
        ),
        (
            "image.recording.discard",
            json!({ "resourceId": "resource" }),
        ),
    ];

    assert_eq!(requests.len(), 34);
    for (method, params) in requests {
        if let Err(error) = service.request_at(method, params, 10_000) {
            assert_ne!(error.code, "NATIVE_SERVICE_METHOD_NOT_FOUND", "{method}");
            assert_ne!(error.code, "IMAGE_INVALID_PARAMS", "{method}");
        }
    }
}

fn begin(service: &ImageService, mime: &str, byte_length: usize, now_ms: u64) -> String {
    service
        .request_at(
            "image.blob.begin",
            json!({ "mime": mime, "byteLength": byte_length }),
            now_ms,
        )
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn append(
    service: &ImageService,
    session_id: &str,
    sequence: u32,
    bytes: &[u8],
    now_ms: u64,
) -> Result<Value, atimage::ImageError> {
    service.request_at(
        "image.blob.append",
        json!({
            "sessionId": session_id,
            "sequence": sequence,
            "base64": STANDARD.encode(bytes)
        }),
        now_ms,
    )
}

fn finish(
    service: &ImageService,
    session_id: &str,
    byte_length: usize,
    sha256: String,
    now_ms: u64,
) -> Result<Value, atimage::ImageError> {
    service.request_at(
        "image.blob.finish",
        json!({
            "sessionId": session_id,
            "byteLength": byte_length,
            "sha256": sha256
        }),
        now_ms,
    )
}

fn encoded_image(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let image = DynamicImage::new_rgba8(width, height);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, format).unwrap();
    output.into_inner()
}
