use atimage::imaging::windows::{normalize_windows, RawWindow};

#[test]
fn filters_noninteractive_windows_and_converts_physical_geometry() {
    let windows = vec![
        raw("Editor", "Document", 200.0, 100.0, 1_600.0, 1_000.0),
        RawWindow {
            minimized: true,
            ..raw("Hidden", "Minimized", 0.0, 0.0, 800.0, 600.0)
        },
        RawWindow {
            layer: 1,
            ..raw("Panel", "System", 0.0, 0.0, 800.0, 60.0)
        },
        RawWindow {
            alpha: 0.01,
            ..raw("Ghost", "Transparent", 0.0, 0.0, 800.0, 600.0)
        },
        raw("Invalid", "NaN", f64::NAN, 0.0, 800.0, 600.0),
        raw("Tiny", "Popup", 0.0, 0.0, 39.0, 100.0),
    ];

    let visible = normalize_windows(windows, 2.0);

    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].owner, "Editor");
    assert_eq!(visible[0].title, "Document");
    assert_eq!((visible[0].x, visible[0].y), (100.0, 50.0));
    assert_eq!((visible[0].width, visible[0].height), (800.0, 500.0));
}

#[test]
fn bounds_public_window_strings_and_falls_back_for_invalid_scale() {
    let owner = format!("Owner\n{}", "x".repeat(400));
    let visible = normalize_windows(vec![raw(&owner, "Title\r", 10.0, 20.0, 100.0, 80.0)], 0.0);

    assert_eq!(visible.len(), 1);
    assert!(!visible[0].owner.contains('\n'));
    assert!(!visible[0].title.contains('\r'));
    assert!(visible[0].owner.chars().count() <= 256);
    assert_eq!((visible[0].x, visible[0].y), (10.0, 20.0));
}

fn raw(owner: &str, title: &str, x: f64, y: f64, width: f64, height: f64) -> RawWindow {
    RawWindow {
        owner: owner.into(),
        title: title.into(),
        x,
        y,
        width,
        height,
        layer: 0,
        alpha: 1.0,
        minimized: false,
    }
}
