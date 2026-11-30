use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::json;
use sha2::{Digest, Sha256};

use atimage::models::ResourceMime;
use atimage::protocol::{RecordingExtension, RecordingFileAppendParams, RecordingFileBeginParams};
use atimage::recording::chunks::{
    validate_container_header, RecordingChunkFile, RecordingChunkFileFactory, RecordingChunkStore,
};
use atimage::resources::ResourceRegistry;
use atimage::service::ImageService;

#[test]
fn writes_strict_chunks_and_finishes_a_path_private_video_resource() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let bytes = webm_bytes();
    let session_id = begin(&service, "video/webm", "webm");

    let first = &bytes[..4];
    let second = &bytes[4..];
    let response = append(&service, &session_id, 0, first).unwrap();
    assert_eq!(response["bytesWritten"], first.len());
    let response = append(&service, &session_id, 1, second).unwrap();
    assert_eq!(response["bytesWritten"], bytes.len());

    let response = finish(&service, &session_id, "webm", &bytes).unwrap();
    assert_eq!(response["mime"], "video/webm");
    assert_eq!(response["byteLength"], bytes.len());
    assert_eq!(response["width"], 0);
    assert_eq!(response["height"], 0);
    let resource_id = response["resourceId"].as_str().unwrap();
    let descriptor = service
        .resources()
        .resolve_current(&resource_id.into(), 2_000)
        .unwrap();
    assert_eq!(std::fs::read(descriptor.path).unwrap(), bytes);
    assert!(!serde_json::to_string(&response)
        .unwrap()
        .contains(directory.path().to_str().unwrap()));
}

#[test]
fn rejects_gaps_oversized_chunks_and_mismatched_finish_metadata() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let bytes = webm_bytes();

    let session_id = begin(&service, "video/webm", "webm");
    let error = append(&service, &session_id, 1, &bytes).unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_CHUNK_SEQUENCE_INVALID");
    append(&service, &session_id, 0, &bytes).unwrap();
    let error = service
        .request_at(
            "image.recording.file.finish",
            json!({
                "sessionId": session_id,
                "extension": "webm",
                "byteLength": bytes.len() + 1,
                "sha256": hex::encode(Sha256::digest(&bytes))
            }),
            1_200,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_LENGTH_MISMATCH");
    let error = service
        .request_at(
            "image.recording.file.cancel",
            json!({ "sessionId": session_id }),
            1_300,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_SESSION_INVALID");

    let oversized = vec![0_u8; 1024 * 1024 + 1];
    let session_id = begin(&service, "video/webm", "webm");
    let error = append(&service, &session_id, 0, &oversized).unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_CHUNK_TOO_LARGE");
    service
        .request_at(
            "image.recording.file.cancel",
            json!({ "sessionId": session_id }),
            1_400,
        )
        .unwrap();
}

#[test]
fn rejects_wrong_checksum_or_container_and_cleans_interrupted_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let bytes = webm_bytes();

    let session_id = begin(&service, "video/webm", "webm");
    append(&service, &session_id, 0, &bytes).unwrap();
    let error = service
        .request_at(
            "image.recording.file.finish",
            json!({
                "sessionId": session_id,
                "extension": "webm",
                "byteLength": bytes.len(),
                "sha256": "0".repeat(64)
            }),
            1_200,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_CHECKSUM_MISMATCH");

    let session_id = begin(&service, "video/webm", "webm");
    append(&service, &session_id, 0, b"not a webm").unwrap();
    let error = finish(&service, &session_id, "webm", b"not a webm").unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_CONTENT_INVALID");

    let session_id = begin(&service, "video/mp4", "mp4");
    append(&service, &session_id, 0, &mp4_bytes()).unwrap();
    service
        .request_at(
            "image.recording.file.cancel",
            json!({ "sessionId": session_id }),
            1_500,
        )
        .unwrap();
    assert_eq!(
        std::fs::read_dir(directory.path().join("recording-work"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn shutdown_terminalizes_unfinished_media_recorder_sessions_with_an_error_event() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let session_id = begin(&service, "video/webm", "webm");
    append(&service, &session_id, 0, &webm_bytes()).unwrap();

    service.shutdown_recording().unwrap();

    assert_eq!(
        std::fs::read_dir(directory.path().join("recording-work"))
            .unwrap()
            .count(),
        0
    );
    let error = service
        .request_at(
            "image.recording.file.cancel",
            json!({ "sessionId": session_id }),
            2_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_STATE_INVALID");
    assert!(service.take_events().unwrap().iter().any(|event| {
        event["type"] == "image.recording.error"
            && event["sessionId"] == session_id
            && event["code"] == "IMAGE_RECORDING_INTERRUPTED"
    }));
}

#[test]
fn allows_only_one_active_media_recorder_session() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();
    let session_id = begin(&service, "video/webm", "webm");

    let error = service
        .request_at(
            "image.recording.file.begin",
            json!({ "mime": "video/webm", "extension": "webm" }),
            1_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_ACTIVE");

    service
        .request_at(
            "image.recording.file.cancel",
            json!({ "sessionId": session_id }),
            1_200,
        )
        .unwrap();
    assert!(begin(&service, "video/webm", "webm").len() > 10);
}

#[test]
fn container_validation_reads_only_the_bounded_header() {
    let mut webm = CountingReader::new(webm_bytes());
    validate_container_header(&mut webm, ResourceMime::Webm).unwrap();
    assert!(webm.bytes_read <= 8);

    let mut mp4 = CountingReader::new(mp4_bytes());
    validate_container_header(&mut mp4, ResourceMime::Mp4).unwrap();
    assert!(mp4.bytes_read <= 8);
}

#[test]
fn partial_write_failure_terminally_removes_the_session_and_file() {
    let directory = tempfile::tempdir().unwrap();
    let resources =
        std::sync::Arc::new(ResourceRegistry::new(directory.path(), "generation-1").unwrap());
    let store = RecordingChunkStore::with_file_factory(
        directory.path(),
        resources,
        std::sync::Arc::new(PartialFailureFactory),
    )
    .unwrap();
    let session_id = store
        .begin(RecordingFileBeginParams {
            mime: "video/webm".to_string(),
            extension: RecordingExtension::Webm,
        })
        .unwrap();

    let error = store
        .append(RecordingFileAppendParams {
            session_id: session_id.clone(),
            sequence: 0,
            base64: STANDARD.encode(webm_bytes()),
        })
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_IO_FAILED");
    assert_eq!(
        std::fs::read_dir(directory.path().join("recording-work"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        store.cancel(&session_id).unwrap_err().code,
        "IMAGE_RECORDING_SESSION_INVALID"
    );
}

fn begin(service: &ImageService, mime: &str, extension: &str) -> String {
    service
        .request_at(
            "image.recording.file.begin",
            json!({ "mime": mime, "extension": extension }),
            1_000,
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
) -> Result<serde_json::Value, atimage::ImageError> {
    service.request_at(
        "image.recording.file.append",
        json!({
            "sessionId": session_id,
            "sequence": sequence,
            "base64": STANDARD.encode(bytes)
        }),
        1_100,
    )
}

fn finish(
    service: &ImageService,
    session_id: &str,
    extension: &str,
    bytes: &[u8],
) -> Result<serde_json::Value, atimage::ImageError> {
    service.request_at(
        "image.recording.file.finish",
        json!({
            "sessionId": session_id,
            "extension": extension,
            "byteLength": bytes.len(),
            "sha256": hex::encode(Sha256::digest(bytes))
        }),
        1_200,
    )
}

fn webm_bytes() -> Vec<u8> {
    [b"\x1a\x45\xdf\xa3".as_slice(), b"atimage-webm"].concat()
}

fn mp4_bytes() -> Vec<u8> {
    [b"\0\0\0\x18ftyp".as_slice(), b"isom-atimage-mp4"].concat()
}

struct CountingReader {
    bytes: std::io::Cursor<Vec<u8>>,
    bytes_read: usize,
}

impl CountingReader {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes: std::io::Cursor::new(bytes),
            bytes_read: 0,
        }
    }
}

impl std::io::Read for CountingReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = std::io::Read::read(&mut self.bytes, buffer)?;
        self.bytes_read += read;
        Ok(read)
    }
}

struct PartialFailureFactory;

impl RecordingChunkFileFactory for PartialFailureFactory {
    fn create(&self, path: &std::path::Path) -> std::io::Result<Box<dyn RecordingChunkFile>> {
        std::fs::write(path, [])?;
        Ok(Box::new(PartialFailureFile { writes: 0 }))
    }
}

struct PartialFailureFile {
    writes: u8,
}

impl std::io::Write for PartialFailureFile {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        if self.writes == 1 {
            Ok(bytes.len().min(2))
        } else {
            Err(std::io::Error::other("injected partial write failure"))
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl RecordingChunkFile for PartialFailureFile {
    fn sync_all(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
