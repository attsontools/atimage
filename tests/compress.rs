mod support;

use std::io::Cursor;
use std::sync::Arc;

use image::{DynamicImage, ImageFormat};
use serde_json::json;

use atimage::service::ImageService;
use support::FakeSelections;

#[test]
fn compresses_valid_items_isolates_failures_and_uses_unique_public_names() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("output");
    std::fs::create_dir(&output).unwrap();
    let first = directory.path().join("private-a.png");
    let second = directory.path().join("private-b.png");
    let broken = directory.path().join("private-broken.png");
    std::fs::write(&first, encoded_image(4, 3, ImageFormat::Png)).unwrap();
    std::fs::write(&second, encoded_image(4, 3, ImageFormat::Png)).unwrap();
    std::fs::write(&broken, b"not an image").unwrap();

    let selections = Arc::new(FakeSelections::default());
    selections.add_file("first", first, "C:\\private\\same.png");
    selections.add_file("second", second, "same.png");
    selections.add_file("broken", broken, "broken.png");
    selections.add_directory("output", output.clone(), "Exports");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();

    let response = service
        .request_at(
            "image.compress",
            json!({
                "inputTokens": ["first", "second", "broken"],
                "outputToken": "output",
                "quality": 80
            }),
            1_000,
        )
        .unwrap();

    assert_eq!(response["succeeded"].as_array().unwrap().len(), 2);
    assert_eq!(response["failed"].as_array().unwrap().len(), 1);
    assert_eq!(response["succeeded"][0]["inputName"], "same.png");
    assert_eq!(
        response["succeeded"][0]["outputName"],
        "same_compressed.png"
    );
    assert_eq!(
        response["succeeded"][1]["outputName"],
        "same_compressed_1.png"
    );
    assert_eq!(response["failed"][0]["inputName"], "broken.png");
    assert!(output.join("same_compressed.png").is_file());
    assert!(output.join("same_compressed_1.png").is_file());
    let encoded = serde_json::to_string(&response).unwrap();
    assert!(!encoded.contains(directory.path().to_str().unwrap()));
}

#[test]
fn rejects_excessive_decoded_dimensions_without_leaving_partial_output() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("output");
    std::fs::create_dir(&output).unwrap();
    let input = directory.path().join("large.png");
    std::fs::write(&input, encoded_image(32_769, 1, ImageFormat::Png)).unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("large", input, "large.png");
    selections.add_directory("output", output.clone(), "Exports");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();

    let response = service
        .request_at(
            "image.compress",
            json!({ "inputTokens": ["large"], "outputToken": "output", "quality": 80 }),
            1_000,
        )
        .unwrap();
    assert_eq!(response["succeeded"].as_array().unwrap().len(), 0);
    assert_eq!(response["failed"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read_dir(output).unwrap().count(), 0);
}

fn encoded_image(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let image = DynamicImage::new_rgba8(width, height);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, format).unwrap();
    output.into_inner()
}
