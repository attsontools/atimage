use std::fs;
use std::time::Duration;

use atimage::models::ImageMime;
use atimage::resources::ResourceRegistry;

#[test]
fn registers_only_regular_files_contained_by_the_service_root() {
    let directory = tempfile::tempdir().unwrap();
    let registry = ResourceRegistry::new(directory.path(), "generation-1").unwrap();
    let tracked = registry.resource_root().join("capture.png");
    fs::write(&tracked, b"png bytes").unwrap();

    let public = registry
        .register(&tracked, ImageMime::Png, 10_000, Duration::from_secs(60))
        .unwrap();
    let descriptor = registry
        .resolve(&public.resource_id, "generation-1", 20_000)
        .unwrap();
    assert_eq!(descriptor.path, tracked.canonicalize().unwrap());
    assert_eq!(descriptor.byte_length, 9);

    let outside = directory
        .path()
        .parent()
        .unwrap()
        .join("outside-image-resource");
    fs::write(&outside, b"outside").unwrap();
    assert_eq!(
        registry
            .register(&outside, ImageMime::Png, 10_000, Duration::from_secs(60))
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_INVALID"
    );
    fs::remove_file(outside).unwrap();

    assert_eq!(
        registry
            .register(
                registry.resource_root(),
                ImageMime::Png,
                10_000,
                Duration::from_secs(60),
            )
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_INVALID"
    );
}

#[test]
fn scopes_resources_to_generation_expiration_and_release() {
    let directory = tempfile::tempdir().unwrap();
    let registry = ResourceRegistry::new(directory.path(), "generation-1").unwrap();
    let tracked = registry.resource_root().join("preview.webp");
    fs::write(&tracked, b"webp bytes").unwrap();
    let public = registry
        .register(&tracked, ImageMime::Webp, 1_000, Duration::from_millis(500))
        .unwrap();

    assert_eq!(
        registry
            .resolve(&public.resource_id, "generation-2", 1_100)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_STALE"
    );
    assert_eq!(
        registry
            .resolve(&public.resource_id, "generation-1", 1_501)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_EXPIRED"
    );

    let tracked2 = registry.resource_root().join("preview-2.webp");
    fs::write(&tracked2, b"webp bytes").unwrap();
    let public2 = registry
        .register(&tracked2, ImageMime::Webp, 2_000, Duration::from_secs(60))
        .unwrap();
    registry.release(&public2.resource_id).unwrap();
    assert!(!tracked2.exists());
    assert_eq!(
        registry
            .resolve(&public2.resource_id, "generation-1", 2_100)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_NOT_FOUND"
    );
}

#[test]
fn registration_physically_reclaims_expired_resources() {
    let directory = tempfile::tempdir().unwrap();
    let registry = ResourceRegistry::new(directory.path(), "generation-1").unwrap();
    let expired_path = registry.resource_root().join("expired.png");
    fs::write(&expired_path, b"expired").unwrap();
    let expired = registry
        .register(
            &expired_path,
            ImageMime::Png,
            1_000,
            Duration::from_millis(500),
        )
        .unwrap();
    let current_path = registry.resource_root().join("current.png");
    fs::write(&current_path, b"current").unwrap();

    registry
        .register(
            &current_path,
            ImageMime::Png,
            1_501,
            Duration::from_secs(60),
        )
        .unwrap();

    assert!(!expired_path.exists());
    assert_eq!(
        registry
            .resolve_current(&expired.resource_id, 1_501)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_NOT_FOUND"
    );
}

#[test]
fn failed_cleanup_stays_unresolvable_without_blocking_registration_and_retries() {
    let directory = tempfile::tempdir().unwrap();
    let registry = ResourceRegistry::new(directory.path(), "generation-1").unwrap();
    let expired_path = registry.resource_root().join("expired.png");
    fs::write(&expired_path, b"expired").unwrap();
    let expired = registry
        .register(
            &expired_path,
            ImageMime::Png,
            1_000,
            Duration::from_millis(500),
        )
        .unwrap();
    fs::remove_file(&expired_path).unwrap();
    fs::create_dir(&expired_path).unwrap();
    let current_path = registry.resource_root().join("current.png");
    fs::write(&current_path, b"current").unwrap();

    let current = registry
        .register(
            &current_path,
            ImageMime::Png,
            1_501,
            Duration::from_secs(60),
        )
        .unwrap();
    assert!(registry
        .resolve_current(&current.resource_id, 1_501)
        .is_ok());
    assert_eq!(
        registry
            .resolve_current(&expired.resource_id, 1_501)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_EXPIRED"
    );
    assert_eq!(
        registry
            .resolve_current(&expired.resource_id, 1_100)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_EXPIRED"
    );

    fs::remove_dir(&expired_path).unwrap();
    let trigger_path = registry.resource_root().join("trigger.png");
    fs::write(&trigger_path, b"trigger").unwrap();
    registry
        .register(
            &trigger_path,
            ImageMime::Png,
            1_502,
            Duration::from_secs(60),
        )
        .unwrap();
    assert_eq!(
        registry
            .resolve_current(&expired.resource_id, 1_502)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_NOT_FOUND"
    );
}

#[test]
fn release_is_idempotent_for_reclaimed_and_pending_cleanup_resources() {
    let directory = tempfile::tempdir().unwrap();
    let registry = ResourceRegistry::new(directory.path(), "generation-1").unwrap();
    let path = registry.resource_root().join("release.png");
    fs::write(&path, b"release").unwrap();
    let resource = registry
        .register(&path, ImageMime::Png, 1_000, Duration::from_secs(60))
        .unwrap();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();

    registry.release(&resource.resource_id).unwrap();
    registry.release(&resource.resource_id).unwrap();
    assert_eq!(
        registry
            .resolve_current(&resource.resource_id, 1_001)
            .unwrap_err()
            .code,
        "IMAGE_RESOURCE_NOT_FOUND"
    );

    fs::remove_dir(&path).unwrap();
    registry.release(&resource.resource_id).unwrap();
    registry.release(&resource.resource_id).unwrap();
}
