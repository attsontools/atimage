use std::sync::Arc;

use atimage::protocol::{RecordingOptions, RecordingSource, Region};
use atimage::recording::native::{
    build_pipeline_plan, normalize_region, scaled_dimensions, NativePreparedSource, NativeRecorder,
    NativeRecordingBackend, NativeRecordingCapabilities,
};
use atimage::ImageError;

#[test]
fn normalizes_source_bounds_and_scales_without_upscaling() {
    assert_eq!(
        normalize_region(
            1_920,
            1_080,
            Region {
                x: 101,
                y: 55,
                width: 801,
                height: 603,
            },
        )
        .unwrap(),
        Region {
            x: 101,
            y: 55,
            width: 800,
            height: 602,
        }
    );
    let error = normalize_region(
        1_920,
        1_080,
        Region {
            x: 1_800,
            y: 0,
            width: 200,
            height: 200,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_REGION_INVALID");

    assert_eq!(scaled_dimensions(3_840, 2_160, "1080"), (1_920, 1_080));
    assert_eq!(scaled_dimensions(2_560, 1_440, "720"), (1_280, 720));
    assert_eq!(scaled_dimensions(1_920, 1_080, "original"), (1_920, 1_080));
    assert_eq!(scaled_dimensions(1_280, 720, "1080"), (1_280, 720));
}

#[test]
fn builds_crop_before_scale_with_bounded_frame_rate_and_bitrate() {
    let plan = build_pipeline_plan(
        1_920,
        1_080,
        Region {
            x: 100,
            y: 50,
            width: 1_280,
            height: 720,
        },
        "720",
        120,
    )
    .unwrap();

    assert_eq!((plan.target_width, plan.target_height), (1_280, 720));
    assert_eq!(plan.frame_rate, 60);
    assert_eq!(plan.bitrate, 4_000_000);
    assert!(plan
        .description
        .contains("videocrop left=100 right=540 top=50 bottom=310"));
    assert!(
        plan.description.find("videocrop").unwrap() < plan.description.find("videoscale").unwrap()
    );

    let full_hd = build_pipeline_plan(
        1_920,
        1_080,
        Region {
            x: 0,
            y: 0,
            width: 1_920,
            height: 1_080,
        },
        "original",
        30,
    )
    .unwrap();
    assert_eq!(full_hd.bitrate, 8_000_000);
}

#[test]
fn enforces_system_microphone_and_window_capabilities_separately() {
    let recorder = NativeRecorder::new(Arc::new(FakeBackend {
        capabilities: NativeRecordingCapabilities {
            supported: true,
            system_audio_supported: false,
            microphone_supported: true,
            window_supported: false,
        },
        prepare_error: None,
    }));

    let error = recorder
        .prepare(RecordingSource::Region, options(true, false))
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_SYSTEM_AUDIO_UNAVAILABLE");
    let error = recorder
        .prepare(RecordingSource::Window, options(false, false))
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_WINDOW_UNAVAILABLE");

    let prepared = recorder
        .prepare(RecordingSource::Region, options(false, true))
        .unwrap();
    assert_eq!(prepared.source_label, "Injected source");
}

#[test]
fn returns_injected_backend_prepare_failures_without_platform_details() {
    let recorder = NativeRecorder::new(Arc::new(FakeBackend {
        capabilities: NativeRecordingCapabilities {
            supported: true,
            system_audio_supported: true,
            microphone_supported: true,
            window_supported: true,
        },
        prepare_error: Some(ImageError::new(
            "IMAGE_RECORDING_BACKEND_FAILED",
            "Recording source could not be prepared",
        )),
    }));

    let error = recorder
        .prepare(RecordingSource::Fullscreen, options(false, false))
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_RECORDING_BACKEND_FAILED");
    assert_eq!(error.message, "Recording source could not be prepared");
}

struct FakeBackend {
    capabilities: NativeRecordingCapabilities,
    prepare_error: Option<ImageError>,
}

impl NativeRecordingBackend for FakeBackend {
    fn capabilities(&self) -> NativeRecordingCapabilities {
        self.capabilities
    }

    fn prepare(
        &self,
        _source: RecordingSource,
        _options: &RecordingOptions,
    ) -> Result<NativePreparedSource, ImageError> {
        if let Some(error) = &self.prepare_error {
            return Err(error.clone());
        }
        Ok(NativePreparedSource {
            source_label: "Injected source".to_string(),
            source_width: 1_920,
            source_height: 1_080,
            preview_png: Vec::new(),
        })
    }
}

fn options(system_audio: bool, microphone: bool) -> RecordingOptions {
    RecordingOptions {
        resolution: "1080".to_string(),
        frame_rate: 30,
        system_audio,
        microphone,
    }
}
