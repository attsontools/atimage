use atimage::models::{PublicResource, ResourceId, ResourceMime};
use atimage::protocol::{parse_request, ImageRequest, IMAGE_METHODS};
use serde_json::{json, to_value};

#[test]
fn exposes_the_exact_image_method_set() {
    assert_eq!(IMAGE_METHODS.len(), 34);
    assert_eq!(
        IMAGE_METHODS,
        [
            "image.compress",
            "image.convert",
            "image.exif.read",
            "image.exif.strip",
            "image.ocr.run",
            "image.file.preview",
            "image.output.write",
            "image.blob.begin",
            "image.blob.append",
            "image.blob.finish",
            "image.blob.cancel",
            "image.capture.capabilities",
            "image.capture.prepare",
            "image.capture.commit",
            "image.capture.ocr",
            "image.capture.pin",
            "image.clipboard.copy",
            "image.capture.shortcut.get",
            "image.capture.shortcut.set",
            "image.recording.shortcut.get",
            "image.recording.shortcut.set",
            "image.recording.capabilities",
            "image.recording.prepare",
            "image.recording.start",
            "image.recording.pause",
            "image.recording.resume",
            "image.recording.stop",
            "image.recording.cancel",
            "image.recording.file.begin",
            "image.recording.file.append",
            "image.recording.file.finish",
            "image.recording.file.cancel",
            "image.recording.save",
            "image.recording.discard",
        ]
    );
}

#[test]
fn rejects_unknown_fields_and_oversized_envelopes() {
    let error = parse_request(
        "image.blob.begin",
        json!({ "mime": "image/png", "byteLength": 10, "extra": true }),
    )
    .unwrap_err();
    assert_eq!(error.code, "IMAGE_INVALID_PARAMS");

    let oversized = "x".repeat(2 * 1024 * 1024);
    let error =
        parse_request("image.file.preview", json!({ "inputToken": oversized })).unwrap_err();
    assert_eq!(error.code, "IMAGE_REQUEST_TOO_LARGE");
}

#[test]
fn validates_batches_quality_dimensions_and_state_ids() {
    let too_many = (0..65)
        .map(|index| format!("token-{index}"))
        .collect::<Vec<_>>();
    assert_eq!(
        parse_request(
            "image.compress",
            json!({ "inputTokens": too_many, "outputToken": "output", "quality": 80 }),
        )
        .unwrap_err()
        .code,
        "IMAGE_INVALID_PARAMS"
    );
    assert_eq!(
        parse_request(
            "image.convert",
            json!({
                "inputTokens": ["input"],
                "outputToken": "output",
                "targetFormat": "png",
                "quality": 0
            }),
        )
        .unwrap_err()
        .code,
        "IMAGE_INVALID_PARAMS"
    );
    assert_eq!(
        parse_request(
            "image.recording.start",
            json!({
                "sessionId": "recording-1",
                "region": { "x": 0, "y": 0, "width": 50000, "height": 10 },
                "resolution": "original",
                "frameRate": 30
            }),
        )
        .unwrap_err()
        .code,
        "IMAGE_INVALID_PARAMS"
    );
    assert_eq!(
        parse_request("image.recording.pause", json!({ "sessionId": "" }),)
            .unwrap_err()
            .code,
        "IMAGE_INVALID_PARAMS"
    );
}

#[test]
fn validates_recording_media_types_without_prefix_confusion() {
    assert!(matches!(
        parse_request(
            "image.recording.file.begin",
            json!({ "mime": "video/webm;codecs=vp9,opus", "extension": "webm" }),
        )
        .unwrap(),
        ImageRequest::RecordingFileBegin(_)
    ));
    assert_eq!(
        parse_request(
            "image.recording.file.begin",
            json!({ "mime": "video/webm-invalid", "extension": "webm" }),
        )
        .unwrap_err()
        .code,
        "IMAGE_INVALID_PARAMS"
    );
}

#[test]
fn parses_mime_enums_and_never_serializes_resource_paths() {
    assert!(matches!(
        parse_request(
            "image.blob.begin",
            json!({ "mime": "image/webp", "byteLength": 12 }),
        )
        .unwrap(),
        ImageRequest::BlobBegin(_)
    ));
    assert_eq!(
        parse_request(
            "image.blob.begin",
            json!({ "mime": "image/gif", "byteLength": 12 }),
        )
        .unwrap_err()
        .code,
        "IMAGE_INVALID_PARAMS"
    );

    let value = to_value(PublicResource {
        resource_id: ResourceId::from("resource-1"),
        mime: ResourceMime::Png,
        byte_length: 42,
        width: 2,
        height: 3,
    })
    .unwrap();
    let encoded = serde_json::to_string(&value).unwrap();
    assert!(!encoded.to_ascii_lowercase().contains("path"));
    assert!(!encoded.contains("/Users/"));
    assert!(!encoded.contains("file://"));
    assert!(!encoded.contains(":\\\\"));
}
