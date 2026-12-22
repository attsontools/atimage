use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use atimage::imaging::capture::{CaptureBackend, CaptureBackendError, CaptureMonitor};
use atimage::imaging::clipboard::{ClipboardImage, ClipboardWriter};
use atimage::imaging::windows::RawWindow;
use atimage::selections::DialogSelections;
use atimage::{ImageError, ImageService, ServiceClient, ServiceServer};
use serde_json::json;

struct DeniedCapture(CaptureBackendError);

impl CaptureBackend for DeniedCapture {
    fn ensure_access(&self) -> Result<(), CaptureBackendError> {
        Err(self.0.clone())
    }
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        unreachable!()
    }
    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        unreachable!()
    }
    fn capture_monitor(&self, _: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        unreachable!()
    }
    fn windows(&self, _: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        unreachable!()
    }
}

struct NoClipboard;
impl ClipboardWriter for NoClipboard {
    fn write(&self, _: ClipboardImage) -> Result<(), ImageError> {
        unreachable!()
    }
}

struct GrantedCapture;
impl CaptureBackend for GrantedCapture {
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        Ok(())
    }
    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        Ok(vec![CaptureMonitor {
            id: "test".into(),
            primary: true,
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            work_area_height: 1,
            scale_factor: 1.0,
            covers_system_ui: true,
        }])
    }
    fn capture_monitor(&self, _: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        Ok(bytes.into_inner())
    }
    fn windows(&self, _: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        Ok(Vec::new())
    }
}

fn service(root: &Path) -> Arc<ImageService> {
    service_with_error(root, CaptureBackendError::PermissionRequired)
}

fn service_with_error(root: &Path, error: CaptureBackendError) -> Arc<ImageService> {
    Arc::new(
        ImageService::with_capture_dependencies(
            root,
            "permission-test",
            Arc::new(DialogSelections::default()),
            Arc::new(DeniedCapture(error)),
            Arc::new(NoClipboard),
        )
        .unwrap(),
    )
}

async fn start(
    root: &Path,
    service: Arc<ImageService>,
) -> (
    ServiceClient,
    tokio::task::JoinHandle<Result<(), atimage::transport::ServiceError>>,
) {
    let endpoint = root.join("service.endpoint.json");
    let server =
        ServiceServer::bind_with_service(endpoint.clone(), root.to_path_buf(), "test", service)
            .await
            .unwrap();
    let running = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, root, "permission-test")
        .await
        .unwrap();
    (client, running)
}

async fn deny(client: &ServiceClient) {
    assert_eq!(
        client
            .request("image.capture.prepare", json!({"mode":"screenshot"}))
            .await
            .unwrap_err()
            .code,
        "IMAGE_CAPTURE_PERMISSION_REQUIRED"
    );
}

async fn retired(running: tokio::task::JoinHandle<Result<(), atimage::transport::ServiceError>>) {
    tokio::time::timeout(Duration::from_secs(2), running)
        .await
        .expect("idle service must retire its cached permission state")
        .unwrap()
        .unwrap();
}

async fn still_available(client: &ServiceClient) {
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(client
        .request("image.capture.shortcut.get", json!({}))
        .await
        .is_ok());
}

#[tokio::test]
async fn delivers_permission_error_before_retiring_an_idle_service_and_releasing_its_lease() {
    let root = tempfile::tempdir().unwrap();
    let (client, running) = start(root.path(), service(root.path())).await;
    deny(&client).await;
    retired(running).await;
    assert!(!root.path().join("service.endpoint.json").exists());

    let granted = Arc::new(
        ImageService::with_capture_dependencies(
            root.path(),
            "new-permission-state",
            Arc::new(DialogSelections::default()),
            Arc::new(GrantedCapture),
            Arc::new(NoClipboard),
        )
        .unwrap(),
    );
    let (replacement, running) = start(root.path(), granted).await;
    let capture = replacement
        .request("image.capture.prepare", json!({"mode":"screenshot"}))
        .await
        .unwrap();
    assert_eq!(capture["width"], 1);
    assert!(capture["resourceId"].is_string());
    replacement.shutdown().await.unwrap();
    running.await.unwrap().unwrap();
}

#[tokio::test]
async fn retains_uploads_until_their_client_cancels_them() {
    let root = tempfile::tempdir().unwrap();
    let (client, running) = start(root.path(), service(root.path())).await;
    let upload = client
        .request(
            "image.blob.begin",
            json!({"mime":"image/png", "byteLength":1}),
        )
        .await
        .unwrap();
    deny(&client).await;
    still_available(&client).await;
    client.request("image.blob.cancel", upload).await.unwrap();
    retired(running).await;
}

#[tokio::test]
async fn retains_unsaved_resources_and_pin_sources_after_denial() {
    let root = tempfile::tempdir().unwrap();
    let service = service(root.path());
    let path = service.resources().resource_root().join("unsaved.png");
    std::fs::write(&path, b"unsaved output").unwrap();
    let registered_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let resource = service
        .resources()
        .register(
            &path,
            atimage::models::ImageMime::Png,
            registered_at,
            Duration::from_secs(60),
        )
        .unwrap();
    let (client, running) = start(root.path(), service.clone()).await;
    deny(&client).await;
    still_available(&client).await;
    assert_eq!(std::fs::read(&path).unwrap(), b"unsaved output");
    service.resources().release(&resource.resource_id).unwrap();
    retired(running).await;
}

#[tokio::test]
async fn failed_expired_resource_cleanup_delays_permission_retirement_until_retry_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let service = service(root.path());
    let path = service.resources().resource_root().join("expired.png");
    std::fs::write(&path, b"expired output").unwrap();
    service
        .resources()
        .register(
            &path,
            atimage::models::ImageMime::Png,
            0,
            Duration::from_millis(1),
        )
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let (client, running) = start(root.path(), service).await;

    deny(&client).await;
    still_available(&client).await;

    std::fs::remove_dir(&path).unwrap();
    retired(running).await;
}

#[tokio::test]
async fn retains_pending_file_grants_until_the_client_consumes_them() {
    let root = tempfile::tempdir().unwrap();
    let service = service(root.path());
    let input = root.path().join("selected.png");
    std::fs::write(&input, b"invalid image").unwrap();
    let token = service.grant_selection("file", input).unwrap();
    let (client, running) = start(root.path(), service).await;
    deny(&client).await;
    still_available(&client).await;
    assert_ne!(
        client
            .request("image.file.preview", json!({"inputToken":token}))
            .await
            .unwrap_err()
            .code,
        "IMAGE_SELECTION_INVALID"
    );
    retired(running).await;
}

#[tokio::test]
async fn permission_recovery_does_not_interrupt_an_external_recording() {
    let root = tempfile::tempdir().unwrap();
    let (client, running) = start(root.path(), service(root.path())).await;
    let recording = client
        .request(
            "image.recording.file.begin",
            json!({"mime":"video/webm", "extension":"webm"}),
        )
        .await
        .unwrap();
    deny(&client).await;
    still_available(&client).await;
    assert_eq!(
        client
            .request(
                "image.recording.file.append",
                json!({"sessionId":recording["sessionId"], "sequence":0, "base64":"GkXfow=="})
            )
            .await
            .unwrap()["bytesWritten"],
        4
    );
    client
        .request("image.recording.file.cancel", recording)
        .await
        .unwrap();
    retired(running).await;
}

#[tokio::test]
async fn cancelled_or_failed_captures_do_not_restart_a_background_service() {
    for (error, expected) in [
        (CaptureBackendError::Cancelled, "IMAGE_CAPTURE_CANCELLED"),
        (
            CaptureBackendError::Failed("device unavailable".into()),
            "IMAGE_CAPTURE_FAILED",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let (client, running) = start(root.path(), service_with_error(root.path(), error)).await;
        assert_eq!(
            client
                .request("image.capture.prepare", json!({"mode":"screenshot"}))
                .await
                .unwrap_err()
                .code,
            expected
        );
        still_available(&client).await;
        running.abort();
        let _ = running.await;
    }
}

#[tokio::test]
async fn a_completed_recording_stays_available_until_explicitly_discarded() {
    let root = tempfile::tempdir().unwrap();
    let (client, running) = start(root.path(), service(root.path())).await;
    let recording = client
        .request(
            "image.recording.file.begin",
            json!({"mime":"video/webm", "extension":"webm"}),
        )
        .await
        .unwrap();
    client
        .request(
            "image.recording.file.append",
            json!({"sessionId":recording["sessionId"], "sequence":0, "base64":"GkXfow=="}),
        )
        .await
        .unwrap();
    let resource = client.request("image.recording.file.finish", json!({"sessionId":recording["sessionId"], "extension":"webm", "byteLength":4, "sha256":"5fd872525fa77d054b86ca7b50927b4d1f860b21ab2b166fdf6c3ed3c4b5d0bc"})).await.unwrap();
    deny(&client).await;
    still_available(&client).await;
    assert!(client
        .resource(resource["resourceId"].as_str().unwrap())
        .await
        .is_ok());
    client
        .request(
            "image.recording.discard",
            json!({"resourceId":resource["resourceId"]}),
        )
        .await
        .unwrap();
    retired(running).await;
}

#[tokio::test]
async fn services_without_a_permission_failure_keep_running_in_the_background() {
    let root = tempfile::tempdir().unwrap();
    let (client, running) = start(root.path(), service(root.path())).await;
    still_available(&client).await;
    client
        .request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+C"}),
        )
        .await
        .unwrap();
    still_available(&client).await;
    running.abort();
    let _ = running.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn permission_recovery_waits_for_other_clients_in_flight_requests_and_their_replies() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Mutex,
    };

    struct DelayedCapture {
        calls: AtomicUsize,
        entered: tokio::sync::Notify,
        resume: Mutex<mpsc::Receiver<()>>,
    }
    impl CaptureBackend for DelayedCapture {
        fn ensure_access(&self) -> Result<(), CaptureBackendError> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                self.entered.notify_one();
                self.resume.lock().unwrap().recv().unwrap();
            }
            Err(CaptureBackendError::PermissionRequired)
        }
        fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
            unreachable!()
        }
        fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
            unreachable!()
        }
        fn capture_monitor(&self, _: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
            unreachable!()
        }
        fn windows(&self, _: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
            unreachable!()
        }
    }
    let root = tempfile::tempdir().unwrap();
    let (resume, receiver) = mpsc::channel();
    let backend = Arc::new(DelayedCapture {
        calls: AtomicUsize::new(0),
        entered: tokio::sync::Notify::new(),
        resume: Mutex::new(receiver),
    });
    let service = Arc::new(
        ImageService::with_capture_dependencies(
            root.path(),
            "g",
            Arc::new(DialogSelections::default()),
            backend.clone(),
            Arc::new(NoClipboard),
        )
        .unwrap(),
    );
    let (client, running) = start(root.path(), service).await;
    let other = ServiceClient::connect(
        &root.path().join("service.endpoint.json"),
        root.path(),
        "other-client",
    )
    .await
    .unwrap();
    let delayed = tokio::spawn(async move {
        deny(&other).await;
    });
    tokio::time::timeout(Duration::from_secs(2), backend.entered.notified())
        .await
        .unwrap();
    deny(&client).await;
    still_available(&client).await;
    resume.send(()).unwrap();
    delayed.await.unwrap();
    retired(running).await;
}
