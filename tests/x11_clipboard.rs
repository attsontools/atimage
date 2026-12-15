#![cfg(target_os = "linux")]

use std::process::{Child, Command};
use std::time::Duration;

use atimage::{imaging::clipboard::ClipboardImage, ServiceClient};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use sha2::{Digest, Sha256};
use x11rb::connection::Connection;
use x11rb::protocol::{xproto::*, Event};
use x11rb::CURRENT_TIME;

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn upload(client: &ServiceClient, image: &ClipboardImage) -> serde_json::Value {
    let png = image.encode_png().unwrap();
    let session = client
        .request(
            "image.blob.begin",
            json!({"mime":"image/png", "byteLength":png.len()}),
        )
        .await
        .unwrap();
    for (sequence, chunk) in png.chunks(512 * 1024).enumerate() {
        client.request("image.blob.append", json!({
            "sessionId":session["sessionId"], "sequence":sequence, "base64":STANDARD.encode(chunk)
        })).await.unwrap();
    }
    let resource = client
        .request(
            "image.blob.finish",
            json!({
                "sessionId":session["sessionId"], "byteLength":png.len(),
                "sha256":hex::encode(Sha256::digest(&png))
            }),
        )
        .await
        .unwrap();
    json!({"resourceId": resource["resourceId"]})
}

async fn copy(client: &ServiceClient, image: &ClipboardImage, method: &str) {
    let params = upload(client, image).await;
    client.request(method, params).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated ATIMAGE_TEST_X11_DISPLAY"]
async fn large_screenshots_are_returned_directly_by_one_owner() {
    let display = std::env::var("ATIMAGE_TEST_X11_DISPLAY").unwrap();
    let (conn, screen) = x11rb::connect(Some(&display)).unwrap();
    let window = conn.generate_id().unwrap();
    conn.create_window(
        0,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &Default::default(),
    )
    .unwrap()
    .check()
    .unwrap();
    let atom = |name| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let clipboard = atom(b"CLIPBOARD");
    let png = atom(b"image/png");
    let owner = || {
        conn.get_selection_owner(clipboard)
            .unwrap()
            .reply()
            .unwrap()
            .owner
    };
    let read = |target| {
        conn.convert_selection(window, clipboard, target, png, CURRENT_TIME)
            .unwrap();
        conn.flush().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            assert!(std::time::Instant::now() < deadline, "selection timed out");
            if let Some(Event::SelectionNotify(event)) = conn.poll_for_event().unwrap() {
                assert_eq!(event.property, png);
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let reply = conn
            .get_property(true, window, png, AtomEnum::ANY, 0, u32::MAX)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!(
            reply.type_, target,
            "expected requested image format instead of INCR"
        );
        assert_eq!(reply.bytes_after, 0);
        image::load_from_memory(&reply.value)
            .unwrap()
            .into_rgba8()
            .into_raw()
    };

    let root = tempfile::tempdir().unwrap();
    let endpoint = root.path().join("endpoint.json");
    let service = Service(
        Command::new(env!("CARGO_BIN_EXE_atimage-service"))
            .env("DISPLAY", display)
            .env_remove("WAYLAND_DISPLAY")
            .arg("--endpoint")
            .arg(&endpoint)
            .arg("--data-directory")
            .arg(root.path())
            .spawn()
            .unwrap(),
    );
    for _ in 0..200 {
        if endpoint.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let client = ServiceClient::connect(&endpoint, root.path(), "x11-test")
        .await
        .unwrap();
    let mut image = ClipboardImage {
        width: 800,
        height: 600,
        rgba: (0..60000u32)
            .flat_map(|n| Sha256::digest(n.to_le_bytes()))
            .collect(),
    };
    assert!(image.encode_png().unwrap().len() > 1024 * 1024);
    let large = upload(&client, &image).await;
    client
        .request("image.capture.commit", large.clone())
        .await
        .unwrap();
    let initial = owner();
    assert_ne!(initial, 0);
    assert!(read(png) == image.rgba);
    let large_pixels = image.rgba;
    image = ClipboardImage {
        width: 1,
        height: 1,
        rgba: vec![1, 2, 3, 0],
    };
    copy(&client, &image, "image.clipboard.copy").await;
    assert_eq!(owner(), initial);
    assert!(read(png) == image.rgba);

    assert_eq!(read(atom(b"image/bmp")), [255, 255, 255, 255]);
    conn.set_selection_owner(window, clipboard, CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(owner(), window);
    image.rgba[1] ^= 255;
    copy(&client, &image, "image.capture.commit").await;
    assert_eq!(owner(), initial);
    assert!(read(png) == image.rgba);
    let small = upload(&client, &image).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::try_join!(
            client.request("image.capture.commit", large),
            client.request("image.clipboard.copy", small)
        )
    })
    .await
    .unwrap()
    .unwrap();
    let pixels = read(png);
    assert!(pixels == large_pixels || pixels == image.rgba);
    assert_eq!(owner(), initial);

    conn.kill_client(initial).unwrap().check().unwrap();
    image.rgba[3] = 255;
    copy(&client, &image, "image.capture.commit").await;
    assert!(read(png) == image.rgba);
    drop(service);
    for _ in 0..100 {
        if owner() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("clipboard owner outlived its service");
}
