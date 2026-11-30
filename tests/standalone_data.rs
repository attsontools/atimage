use std::path::PathBuf;

use atimage::{resolve_standalone_data_directory, DataDirectoryEnvironment};

#[test]
fn standalone_resolves_the_same_image_service_root_as_at_tool() {
    let home = PathBuf::from("/Users/tester");
    let app_data = PathBuf::from("C:/Users/tester/AppData/Roaming");
    let xdg = PathBuf::from("/home/tester/.data");

    assert_eq!(
        resolve_standalone_data_directory(
            "macos",
            &DataDirectoryEnvironment {
                home: Some(home.clone()),
                ..Default::default()
            },
        )
        .unwrap(),
        home.join("Library/Application Support/com.attson.attool/native-services/com.attson.image")
    );
    assert_eq!(
        resolve_standalone_data_directory(
            "windows",
            &DataDirectoryEnvironment {
                app_data: Some(app_data.clone()),
                ..Default::default()
            },
        )
        .unwrap(),
        app_data.join("com.attson.attool/native-services/com.attson.image")
    );
    assert_eq!(
        resolve_standalone_data_directory(
            "linux",
            &DataDirectoryEnvironment {
                xdg_data: Some(xdg.clone()),
                ..Default::default()
            },
        )
        .unwrap(),
        xdg.join("com.attson.attool/native-services/com.attson.image")
    );
}

#[test]
fn linux_fallback_and_legacy_directories_are_never_inspected_or_modified() {
    let temporary = tempfile::tempdir().unwrap();
    let home = temporary.path();
    let legacy = home.join("Library/Application Support/com.attson.attool");
    std::fs::create_dir_all(&legacy).unwrap();
    let marker = legacy.join("image-settings.json");
    std::fs::write(&marker, b"legacy-must-stay").unwrap();
    let resolved = resolve_standalone_data_directory(
        "linux",
        &DataDirectoryEnvironment {
            home: Some(home.to_path_buf()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        resolved,
        home.join(".local/share/com.attson.attool/native-services/com.attson.image")
    );
    assert!(!resolved.exists());
    assert_eq!(std::fs::read(marker).unwrap(), b"legacy-must-stay");
    assert!(resolve_standalone_data_directory("windows", &Default::default()).is_err());
}
