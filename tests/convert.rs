mod support;

use std::io::Cursor;
use std::sync::Arc;

use image::{DynamicImage, ImageFormat, ImageReader};
use serde_json::json;

use atimage::service::ImageService;
use support::FakeSelections;

#[test]
fn converts_to_the_requested_format_and_never_overwrites_existing_outputs() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("output");
    std::fs::create_dir(&output).unwrap();
    std::fs::write(output.join("photo.jpg"), b"existing").unwrap();
    let input = directory.path().join("private.png");
    std::fs::write(&input, encoded_image()).unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("input", input, "C:\\private\\photo.png");
    selections.add_directory("output", output.clone(), "Exports");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();

    let response = service
        .request_at(
            "image.convert",
            json!({
                "inputTokens": ["input"],
                "outputToken": "output",
                "targetFormat": "jpg",
                "quality": 75
            }),
            1_000,
        )
        .unwrap();

    assert_eq!(response["succeeded"][0]["inputName"], "photo.png");
    assert_eq!(response["succeeded"][0]["outputName"], "photo_1.jpg");
    assert_eq!(
        std::fs::read(output.join("photo.jpg")).unwrap(),
        b"existing"
    );
    let reader = ImageReader::open(output.join("photo_1.jpg"))
        .unwrap()
        .with_guessed_format()
        .unwrap();
    assert_eq!(reader.format(), Some(ImageFormat::Jpeg));
}

fn encoded_image() -> Vec<u8> {
    let image = DynamicImage::new_rgba8(3, 2);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png).unwrap();
    output.into_inner()
}
