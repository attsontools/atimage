mod support;

use std::io::Cursor;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use image::{DynamicImage, ImageFormat};
use serde_json::json;
use sha2::{Digest, Sha256};

use atimage::service::ImageService;
use support::FakeSelections;

#[test]
fn previews_a_selected_image_as_a_tracked_path_free_resource() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("private-source.png");
    std::fs::write(&input, png_bytes()).unwrap();
    let selections = Arc::new(FakeSelections::default());
    selections.add_file("input", input.clone(), "C:\\private\\preview.png");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();

    let response = service
        .request_at(
            "image.file.preview",
            json!({ "inputToken": "input" }),
            1_000,
        )
        .unwrap();
    std::fs::remove_file(input).unwrap();

    assert_eq!(response["name"], "preview.png");
    assert_eq!(response["mime"], "image/png");
    assert_eq!(response["width"], 3);
    assert_eq!(response["height"], 2);
    assert!(response["resourceId"].as_str().is_some());
    assert!(!serde_json::to_string(&response)
        .unwrap()
        .contains(directory.path().to_str().unwrap()));
}

#[test]
fn removes_temporary_output_when_atomic_replacement_fails() {
    let directory = tempfile::tempdir().unwrap();
    let selections = Arc::new(FakeSelections::default());
    let target_directory = directory.path().join("chosen.png");
    std::fs::create_dir(&target_directory).unwrap();
    selections.add_save_target("save", target_directory.clone(), "chosen.png");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();
    let resource_id = upload(&service, &png_bytes());

    let error = service
        .request_at(
            "image.output.write",
            json!({ "resourceId": resource_id, "outputToken": "save" }),
            2_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_OUTPUT_FAILED");
    assert!(target_directory.is_dir());
    assert!(std::fs::read_dir(directory.path())
        .unwrap()
        .all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".atimage-")));
}

#[test]
fn writes_a_completed_resource_only_to_a_consumed_save_target() {
    let directory = tempfile::tempdir().unwrap();
    let selections = Arc::new(FakeSelections::default());
    let target = directory.path().join("chosen.png");
    std::fs::write(&target, b"old bytes").unwrap();
    selections.add_save_target("save", target.clone(), "chosen.png");
    let service = ImageService::with_processing_dependencies(
        directory.path().join("service"),
        "generation-1",
        selections,
    )
    .unwrap();
    let bytes = png_bytes();
    let resource_id = upload(&service, &bytes);

    let response = service
        .request_at(
            "image.output.write",
            json!({ "resourceId": resource_id, "outputToken": "save" }),
            2_000,
        )
        .unwrap();
    assert_eq!(response["name"], "chosen.png");
    assert_eq!(response["byteLength"], bytes.len());
    assert_eq!(std::fs::read(&target).unwrap(), bytes);

    let error = service
        .request_at(
            "image.output.write",
            json!({ "resourceId": resource_id, "outputToken": "save" }),
            2_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SELECTION_INVALID");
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
    let image = DynamicImage::new_rgba8(3, 2);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png).unwrap();
    output.into_inner()
}
