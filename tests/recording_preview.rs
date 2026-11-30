use std::sync::Arc;
use std::time::Duration;

use atimage::models::{ResourceId, ResourceMime};
use atimage::recording::preview::{parse_byte_range, prepare_response, ByteRange, PreviewMethod};
use atimage::resources::ResourceRegistry;

#[test]
fn parses_bounded_open_and_suffix_ranges() {
    assert_eq!(
        parse_byte_range("bytes=10-19", 100),
        Ok(ByteRange { start: 10, end: 19 })
    );
    assert_eq!(
        parse_byte_range("bytes=90-", 100),
        Ok(ByteRange { start: 90, end: 99 })
    );
    assert_eq!(
        parse_byte_range("bytes=-12", 100),
        Ok(ByteRange { start: 88, end: 99 })
    );
    assert_eq!(
        parse_byte_range("bytes=-200", 100),
        Ok(ByteRange { start: 0, end: 99 })
    );
}

#[test]
fn rejects_invalid_multiple_and_unsatisfiable_ranges() {
    for value in [
        "items=0-1",
        "bytes=",
        "bytes=-0",
        "bytes=20-10",
        "bytes=100-",
        "bytes=0-1,5-6",
    ] {
        assert_eq!(parse_byte_range(value, 100), Err(()), "{value}");
    }
    assert_eq!(parse_byte_range("bytes=0-1", 0), Err(()));
}

#[test]
fn prepares_get_head_and_partial_video_responses_without_loading_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let resources = Arc::new(ResourceRegistry::new(directory.path(), "generation-1").unwrap());
    let webm = register(&resources, ResourceMime::Webm, b"0123456789");
    let mp4 = register(&resources, ResourceMime::Mp4, b"abcdefghij");

    let response = prepare_response(&resources, &webm, PreviewMethod::Get, None, 2_000).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "video/webm");
    assert_eq!(response.content_length, 10);
    assert_eq!(response.content_range, None);
    let body = response.body.unwrap();
    assert_eq!(body.offset, 0);
    assert_eq!(body.length, 10);
    assert_eq!(std::fs::read(body.path).unwrap(), b"0123456789");

    let response = prepare_response(&resources, &mp4, PreviewMethod::Head, None, 2_000).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "video/mp4");
    assert_eq!(response.content_length, 10);
    assert!(response.body.is_none());

    let response = prepare_response(
        &resources,
        &webm,
        PreviewMethod::Get,
        Some("bytes=2-5"),
        2_000,
    )
    .unwrap();
    assert_eq!(response.status, 206);
    assert_eq!(response.content_length, 4);
    assert_eq!(response.content_range.as_deref(), Some("bytes 2-5/10"));
    let body = response.body.unwrap();
    assert_eq!(body.offset, 2);
    assert_eq!(body.length, 4);
}

#[test]
fn returns_416_and_rejects_revoked_or_non_video_resources() {
    let directory = tempfile::tempdir().unwrap();
    let resources = Arc::new(ResourceRegistry::new(directory.path(), "generation-1").unwrap());
    let webm = register(&resources, ResourceMime::Webm, b"0123456789");

    let response = prepare_response(
        &resources,
        &webm,
        PreviewMethod::Get,
        Some("bytes=20-30"),
        2_000,
    )
    .unwrap();
    assert_eq!(response.status, 416);
    assert_eq!(response.content_length, 0);
    assert_eq!(response.content_range.as_deref(), Some("bytes */10"));
    assert!(response.body.is_none());

    let png = register(&resources, ResourceMime::Png, b"not-a-video");
    let error = prepare_response(&resources, &png, PreviewMethod::Get, None, 2_000).unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_RESOURCE_INVALID");

    resources.release(&webm).unwrap();
    let error = prepare_response(&resources, &webm, PreviewMethod::Get, None, 2_000).unwrap_err();
    assert_eq!(error.code, "IMAGE_RESOURCE_NOT_FOUND");
}

fn register(resources: &ResourceRegistry, mime: ResourceMime, contents: &[u8]) -> ResourceId {
    let path = resources
        .resource_root()
        .join(format!("preview.{}", mime.extension()));
    std::fs::write(&path, contents).unwrap();
    resources
        .register(&path, mime, 1_000, Duration::from_secs(60))
        .unwrap()
        .resource_id
}
