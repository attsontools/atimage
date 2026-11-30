mod support;

use std::io::Cursor;
use std::sync::Arc;

use image::{DynamicImage, ImageFormat};
use serde_json::json;

use atimage::service::ImageService;
use support::FakeSelections;

#[test]
fn returns_an_empty_list_when_a_jpeg_has_no_exif() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("private.jpg");
    std::fs::write(&input, jpeg_bytes()).unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("input", input, "photo.jpg");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();

    let response = service
        .request_at("image.exif.read", json!({ "inputToken": "input" }), 1_000)
        .unwrap();
    assert_eq!(response, json!([]));
}

#[test]
fn strips_exif_segments_into_a_unique_new_jpeg_without_exposing_paths() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("private.jpg");
    std::fs::write(&input, jpeg_with_exif_segment()).unwrap();
    let output = directory.path().join("output");
    std::fs::create_dir(&output).unwrap();
    std::fs::write(output.join("photo_no_exif.jpg"), b"existing").unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("input", input, "photo.jpg");
    selections.add_directory("output", output.clone(), "Exports");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();

    let response = service
        .request_at(
            "image.exif.strip",
            json!({ "inputToken": "input", "outputToken": "output" }),
            1_000,
        )
        .unwrap();
    assert_eq!(response["outputName"], "photo_no_exif_1.jpg");
    let cleaned = std::fs::read(output.join("photo_no_exif_1.jpg")).unwrap();
    assert!(!cleaned.windows(6).any(|window| window == b"Exif\0\0"));
    assert!(image::load_from_memory_with_format(&cleaned, ImageFormat::Jpeg).is_ok());
    assert!(!serde_json::to_string(&response)
        .unwrap()
        .contains(directory.path().to_str().unwrap()));
}

fn jpeg_bytes() -> Vec<u8> {
    let image = DynamicImage::new_rgb8(2, 2);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Jpeg).unwrap();
    output.into_inner()
}

fn jpeg_with_exif_segment() -> Vec<u8> {
    let jpeg = jpeg_bytes();
    let payload = b"Exif\0\0test";
    let length = (payload.len() + 2) as u16;
    let mut output = Vec::with_capacity(jpeg.len() + payload.len() + 4);
    output.extend_from_slice(&jpeg[..2]);
    output.extend_from_slice(&[0xff, 0xe1]);
    output.extend_from_slice(&length.to_be_bytes());
    output.extend_from_slice(payload);
    output.extend_from_slice(&jpeg[2..]);
    output
}
