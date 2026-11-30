use std::sync::Arc;
use std::time::Duration;

use atimage::{negotiate, HandshakeRequest, ImageService, ServiceClient, ServiceServer, APP_ID};
use serde_json::json;

fn handshake() -> HandshakeRequest {
    HandshakeRequest {
        protocol_version: 1,
        app_id: APP_ID.into(),
        client_id: "test".into(),
        request_id: "handshake".into(),
        host_api: "2.x".into(),
        data_api: "1.x".into(),
        service_api: "1.x".into(),
        data_directory: "/expected".into(),
        token: "secret".into(),
    }
}

#[test]
fn strict_handshake_rejects_identity_protocol_token_directory_versions_and_unknown_fields() {
    assert_eq!(APP_ID, "com.attson.image");
    let valid = handshake();
    let response = negotiate(&valid, "secret", "/expected").unwrap();
    assert_eq!(response.protocol_version, 1);
    assert_eq!(response.capabilities.image_process, true);
    assert_eq!(response.capabilities.image_capture, true);
    for field in [
        "appId",
        "protocolVersion",
        "token",
        "dataDirectory",
        "hostApi",
        "dataApi",
        "serviceApi",
        "clientId",
        "requestId",
    ] {
        let mut invalid = serde_json::to_value(&valid).unwrap();
        invalid[field] = if field == "protocolVersion" {
            json!(2)
        } else {
            json!("")
        };
        let request = serde_json::from_value(invalid).unwrap();
        assert!(
            negotiate(&request, "secret", "/expected").is_err(),
            "{field}"
        );
    }
    let mut invalid = serde_json::to_value(&valid).unwrap();
    invalid["extra"] = json!(true);
    assert!(serde_json::from_value::<HandshakeRequest>(invalid).is_err());
}

#[tokio::test]
async fn requests_events_and_reconnect_preserve_background_settings() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("service.endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), env!("CARGO_PKG_VERSION"))
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = Arc::new(
        ServiceClient::connect(&endpoint, &data, "first")
            .await
            .unwrap(),
    );
    let mut events = client.subscribe();
    let (capture, recording) = tokio::join!(
        client.request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+C"})
        ),
        client.request("image.recording.shortcut.get", json!({})),
    );
    assert_eq!(capture.unwrap()["shortcut"], "Alt+Shift+C");
    assert!(recording.unwrap()["shortcut"].is_string());
    let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(event["type"], "host.shortcuts.sync");
    assert!(!serde_json::to_string(&event)
        .unwrap()
        .contains(data.to_str().unwrap()));
    assert_eq!(
        client
            .request("ai.sessions.list", json!({}))
            .await
            .unwrap_err()
            .code,
        "NATIVE_SERVICE_METHOD_NOT_FOUND"
    );
    let error = client
        .request(
            "image.capture.shortcut.get",
            json!({"oversize":"x".repeat(2*1024*1024)}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SERVICE_REQUEST_TOO_LARGE");
    drop(events);
    drop(client);
    let replacement = ServiceClient::connect(&endpoint, &data, "second")
        .await
        .unwrap();
    assert_eq!(
        replacement
            .request("image.capture.shortcut.get", json!({}))
            .await
            .unwrap()["shortcut"],
        "Alt+Shift+C"
    );
    stop.notify_one();
    task.await.unwrap().unwrap();
    assert!(!endpoint.exists());
}

#[tokio::test]
async fn stop_invalidates_resources_uploads_recordings_and_shortcut_registrations() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("service.endpoint.json");
    let service = Arc::new(ImageService::new(&data, "generation").unwrap());
    let upload = service
        .request(
            "image.blob.begin",
            json!({"mime":"image/png", "byteLength":1}),
        )
        .unwrap();
    let path = service.resources().resource_root().join("test.png");
    std::fs::write(&path, b"test").unwrap();
    let resource = service
        .resources()
        .register(
            &path,
            atimage::models::ImageMime::Png,
            0,
            Duration::from_secs(60),
        )
        .unwrap();
    let server = ServiceServer::bind_with_service(endpoint, data.clone(), "test", service.clone())
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    stop.notify_one();
    task.await.unwrap().unwrap();
    assert!(!path.exists());
    assert!(service
        .resources()
        .resolve_current(&resource.resource_id, 1)
        .is_err());
    assert_eq!(
        std::fs::read_dir(data.join("blob-uploads"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        service
            .request(
                "image.blob.cancel",
                json!({"sessionId":upload["sessionId"]})
            )
            .unwrap_err()
            .code,
        "IMAGE_SERVICE_STOPPED"
    );
    let events = service.take_events().unwrap();
    assert!(events
        .iter()
        .any(|event| event["type"] == "host.shortcuts.sync" && event["entries"] == json!([])));
}

#[tokio::test]
async fn singleton_lease_rejects_a_second_server() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("service.endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "1")
        .await
        .unwrap();
    let error = ServiceServer::bind(endpoint, data, "1")
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "IMAGE_SERVICE_ALREADY_RUNNING");
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    stop.notify_one();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn recovery_cleans_only_abandoned_work_inside_the_new_service_root() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("native-services/com.attson.image");
    for directory in [
        "resources",
        "blob-uploads",
        "recording-work",
        "capture-work",
    ] {
        std::fs::create_dir_all(data.join(directory)).unwrap();
        std::fs::write(
            data.join(directory).join("abandoned.part"),
            b"old-generation",
        )
        .unwrap();
    }
    let legacy = temporary.path().join("legacy-image-cache");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("keep.png"), b"legacy").unwrap();
    let server = ServiceServer::bind(data.join("endpoint.json"), data.clone(), "1")
        .await
        .unwrap();
    for directory in [
        "resources",
        "blob-uploads",
        "recording-work",
        "capture-work",
    ] {
        assert_eq!(
            std::fs::read_dir(data.join(directory)).unwrap().count(),
            0,
            "{directory}"
        );
    }
    assert_eq!(std::fs::read(legacy.join("keep.png")).unwrap(), b"legacy");
    drop(server);
}

#[cfg(unix)]
#[tokio::test]
async fn recovery_rejects_work_directories_that_redirect_outside_the_service_root() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let legacy = temporary.path().join("legacy");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("keep.png"), b"legacy").unwrap();
    std::os::unix::fs::symlink(&legacy, data.join("resources")).unwrap();
    assert!(ServiceServer::bind(data.join("endpoint.json"), data, "1")
        .await
        .is_err());
    assert_eq!(std::fs::read(legacy.join("keep.png")).unwrap(), b"legacy");
}

#[tokio::test]
async fn authenticated_private_resource_and_selection_operations_are_separate_from_image_methods() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("service.endpoint.json");
    let input = temporary.path().join("input.png");
    image::RgbaImage::new(2, 2).save(&input).unwrap();
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "1")
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, &data, "trusted-shell")
        .await
        .unwrap();
    let token = client.grant_selection("file", &input).await.unwrap();
    assert!(!token.contains(input.to_str().unwrap()));
    let preview = client
        .request("image.file.preview", json!({"inputToken":token}))
        .await
        .unwrap();
    assert!(!preview.to_string().contains(data.to_str().unwrap()));
    let descriptor = client
        .resource(preview["resourceId"].as_str().unwrap())
        .await
        .unwrap();
    assert!(std::path::Path::new(descriptor["path"].as_str().unwrap())
        .starts_with(data.canonicalize().unwrap()));
    assert_eq!(
        client
            .request("image.file.preview", json!({"inputToken":input}))
            .await
            .unwrap_err()
            .code,
        "IMAGE_SELECTION_INVALID"
    );
    stop.notify_one();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn client_rejects_an_oversized_handshake_before_eof() {
    use atimage::{write_endpoint, Endpoint};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let temporary = tempfile::tempdir().unwrap();
    let endpoint = temporary.path().join("endpoint.json");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    write_endpoint(
        &endpoint,
        &Endpoint {
            port: listener.local_addr().unwrap().port(),
            token: "secret".into(),
            service_version: "1".into(),
        },
    )
    .unwrap();
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (reader, mut writer) = stream.into_split();
        let mut line = Vec::new();
        BufReader::new(reader)
            .read_until(b'\n', &mut line)
            .await
            .unwrap();
        let _ = writer.write_all(&vec![b'a'; 2 * 1024 * 1024 + 1]).await;
        std::future::pending::<()>().await;
    });
    let error = tokio::time::timeout(
        Duration::from_secs(1),
        ServiceClient::connect(&endpoint, temporary.path(), "oversized"),
    )
    .await
    .unwrap()
    .err()
    .unwrap();
    assert_eq!(error.code, "IMAGE_SERVICE_RESPONSE_TOO_LARGE");
    peer.abort();
}

#[tokio::test]
async fn oversized_service_responses_return_a_bounded_error_instead_of_hanging() {
    use atimage::imaging::ocr::{
        OcrCommand, OcrEngine, OcrProcessOutput, OcrProcessStatus, OcrRunner, OcrRuntime,
    };
    use atimage::selections::{DialogSelections, SelectionResolver};
    struct EscapedOutput;
    impl OcrRunner for EscapedOutput {
        fn run(&self, _: OcrCommand) -> Result<OcrProcessOutput, atimage::ImageError> {
            Ok(OcrProcessOutput {
                status: OcrProcessStatus::Success,
                stdout: vec![1; 1024 * 1024],
                stderr: vec![],
            })
        }
    }
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path();
    let input = data.join("input.png");
    image::RgbaImage::new(2, 2).save(&input).unwrap();
    let program = data.join("tesseract");
    std::fs::write(&program, b"fixture").unwrap();
    let runtime = OcrRuntime::new(data, program, None::<&std::path::Path>).unwrap();
    let selections = Arc::new(DialogSelections::default());
    let token = selections.grant("file", input).unwrap();
    let service = Arc::new(
        ImageService::with_ocr_dependencies(
            data,
            "generation",
            selections,
            OcrEngine::new(runtime, Arc::new(EscapedOutput)),
        )
        .unwrap(),
    );
    let endpoint = data.join("endpoint.json");
    let server = ServiceServer::bind_with_service(endpoint.clone(), data.into(), "1", service)
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, data, "oversized-response")
        .await
        .unwrap();
    let response = tokio::time::timeout(
        Duration::from_secs(1),
        client.request(
            "image.ocr.run",
            json!({"inputToken":token,"languages":"eng"}),
        ),
    )
    .await;
    stop.notify_one();
    task.await.unwrap().unwrap();
    assert_eq!(
        response
            .expect("oversized results must receive an error reply")
            .unwrap_err()
            .code,
        "IMAGE_SERVICE_RESPONSE_TOO_LARGE"
    );
}

#[tokio::test]
async fn shortcut_acknowledgements_are_revisioned_and_cannot_roll_back_a_newer_aba_setting() {
    use atimage::transport::{ShortcutAcknowledgement, ShortcutRegistrationFailure};
    let root = tempfile::tempdir().unwrap();
    let endpoint = root.path().join("endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), root.path().into(), "1")
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, root.path(), "ack")
        .await
        .unwrap();
    let initial = client.shortcut_state().await.unwrap();
    client
        .request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+C"}),
        )
        .await
        .unwrap();
    let attempted = client.shortcut_state().await.unwrap();
    client
        .request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+D"}),
        )
        .await
        .unwrap();
    client
        .request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+C"}),
        )
        .await
        .unwrap();
    let current = client.shortcut_state().await.unwrap();
    assert!(current.revision > attempted.revision);
    let result = client
        .acknowledge_shortcuts(ShortcutAcknowledgement {
            revision: attempted.revision,
            desired: attempted.desired,
            installed: Some(initial.desired),
            error: Some(ShortcutRegistrationFailure::RegistrationFailed),
        })
        .await
        .unwrap();
    assert!(!result.applied);
    assert_eq!(result.state, current);
    assert_eq!(
        client
            .request("image.capture.shortcut.get", json!({}))
            .await
            .unwrap()["registrationError"],
        serde_json::Value::Null
    );
    stop.notify_one();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn registration_and_rollback_failures_are_visible_in_path_free_public_shortcut_responses() {
    use atimage::transport::{ShortcutAcknowledgement, ShortcutRegistrationFailure};
    let root = tempfile::tempdir().unwrap();
    let endpoint = root.path().join("endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), root.path().into(), "1")
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, root.path(), "ack")
        .await
        .unwrap();
    let installed = client.shortcut_state().await.unwrap().desired;
    client
        .request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+C"}),
        )
        .await
        .unwrap();
    let attempted = client.shortcut_state().await.unwrap();
    client
        .acknowledge_shortcuts(ShortcutAcknowledgement {
            revision: attempted.revision,
            desired: attempted.desired,
            installed: Some(installed.clone()),
            error: Some(ShortcutRegistrationFailure::RegistrationFailed),
        })
        .await
        .unwrap();
    let public = client
        .request("image.capture.shortcut.get", json!({}))
        .await
        .unwrap();
    assert_eq!(public["shortcut"], installed.capture_shortcut);
    assert!(public["registrationError"]
        .as_str()
        .unwrap()
        .contains("registration failed"));
    assert!(!public.to_string().contains(root.path().to_str().unwrap()));
    let persisted: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.path().join("settings.json")).unwrap()).unwrap();
    assert_eq!(persisted["captureShortcut"], installed.capture_shortcut);
    let restored = client.shortcut_state().await.unwrap();
    client
        .acknowledge_shortcuts(ShortcutAcknowledgement {
            revision: restored.revision,
            desired: restored.desired.clone(),
            installed: Some(restored.desired),
            error: None,
        })
        .await
        .unwrap();
    assert!(
        client
            .request("image.capture.shortcut.get", json!({}))
            .await
            .unwrap()["registrationError"]
            .is_string(),
        "acknowledging the restored pair must retain the initiating failure"
    );
    client
        .request(
            "image.capture.shortcut.set",
            json!({"shortcut":"Alt+Shift+D"}),
        )
        .await
        .unwrap();
    let attempted = client.shortcut_state().await.unwrap();
    client
        .acknowledge_shortcuts(ShortcutAcknowledgement {
            revision: attempted.revision,
            desired: attempted.desired,
            installed: None,
            error: Some(ShortcutRegistrationFailure::RollbackFailed),
        })
        .await
        .unwrap();
    let public = client
        .request("image.capture.shortcut.get", json!({}))
        .await
        .unwrap();
    assert_eq!(public["shortcut"], "Alt+Shift+D");
    assert!(public["registrationError"]
        .as_str()
        .unwrap()
        .contains("rollback failed"));
    assert!(public["registrationError"]
        .as_str()
        .unwrap()
        .contains("unknown"));
    assert!(!public.to_string().contains(root.path().to_str().unwrap()));
    let retry = client.shortcut_state().await.unwrap();
    client
        .acknowledge_shortcuts(ShortcutAcknowledgement {
            revision: retry.revision,
            desired: retry.desired.clone(),
            installed: Some(retry.desired),
            error: None,
        })
        .await
        .unwrap();
    assert!(
        client
            .request("image.capture.shortcut.get", json!({}))
            .await
            .unwrap()["registrationError"]
            .is_null(),
        "a successful retry must replace unknown registration health"
    );
    stop.notify_one();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn late_subscriber_receives_initial_shortcut_sync() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "1")
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, &data, "late")
        .await
        .unwrap();
    client
        .request("image.capture.shortcut.get", json!({}))
        .await
        .unwrap();
    let mut events = client.subscribe();
    let event = tokio::time::timeout(Duration::from_millis(100), events.recv())
        .await
        .expect("initial desired shortcuts must be replayable")
        .unwrap();
    assert_eq!(event["type"], "host.shortcuts.sync");
    stop.notify_one();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_lost_connection_revokes_desired_shortcut_registrations() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "1")
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, &data, "cleanup")
        .await
        .unwrap();
    let mut events = client.subscribe();
    client
        .request("image.capture.shortcut.get", json!({}))
        .await
        .unwrap();
    stop.notify_one();
    task.await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_millis(250), async {
        loop {
            let event = events.recv().await.unwrap();
            if event["type"] == "host.shortcuts.sync" && event["entries"] == json!([]) {
                return;
            }
        }
    })
    .await
    .expect("service loss must unregister shortcuts without another page request");
}

#[cfg(unix)]
#[tokio::test]
async fn endpoint_and_lease_tokens_are_private_to_the_current_user() {
    use std::os::unix::fs::PermissionsExt;
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "1")
        .await
        .unwrap();
    assert_eq!(
        std::fs::metadata(&endpoint).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(data.join("service.lock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    drop(server);
}

#[tokio::test]
async fn dropping_a_running_server_cleans_up_its_endpoint_and_uploads() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "1")
        .await
        .unwrap();
    let task = tokio::spawn(server.run());
    let client = ServiceClient::connect(&endpoint, &data, "drop")
        .await
        .unwrap();
    client
        .request(
            "image.blob.begin",
            json!({"mime":"image/png", "byteLength":1}),
        )
        .await
        .unwrap();
    task.abort();
    let _ = task.await;
    assert!(!endpoint.exists());
    assert_eq!(
        std::fs::read_dir(data.join("blob-uploads"))
            .unwrap()
            .count(),
        0
    );
}

#[cfg(unix)]
#[tokio::test]
async fn termination_signal_closes_incomplete_uploads_before_process_exit() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("service");
    let endpoint = data.join("endpoint.json");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_atimage-service"))
        .arg("--endpoint")
        .arg(&endpoint)
        .arg("--data-directory")
        .arg(&data)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !endpoint.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let client = ServiceClient::connect(&endpoint, &data, "signal")
        .await
        .unwrap();
    client
        .request(
            "image.blob.begin",
            json!({"mime":"image/png", "byteLength":1}),
        )
        .await
        .unwrap();
    assert!(std::process::Command::new("/bin/kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .unwrap()
        .success());
    let _ = child.wait();
    assert!(!endpoint.exists());
    assert_eq!(
        std::fs::read_dir(data.join("blob-uploads"))
            .unwrap()
            .count(),
        0
    );
}
