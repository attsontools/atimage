use std::path::Path;
use std::sync::Arc;

use serde::Serialize;

use crate::protocol::{RecordingOptions, RecordingSource, Region};
use crate::ImageError;

#[cfg(target_os = "linux")]
#[path = "native_linux.rs"]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::LinuxNativeBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeRecordingCapabilities {
    pub supported: bool,
    pub system_audio_supported: bool,
    pub microphone_supported: bool,
    pub window_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePreparedSource {
    pub source_label: String,
    pub source_width: u32,
    pub source_height: u32,
    pub preview_png: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelinePlan {
    pub description: String,
    pub target_width: u32,
    pub target_height: u32,
    pub frame_rate: u32,
    pub bitrate: u32,
}

pub type NativeRecordingTerminalHandler = Arc<dyn Fn(String, ImageError) + Send + Sync>;

pub trait NativeRecordingBackend: Send + Sync {
    fn set_terminal_handler(&self, _handler: NativeRecordingTerminalHandler) {}

    fn capabilities(&self) -> NativeRecordingCapabilities;

    fn prepare(
        &self,
        source: RecordingSource,
        options: &RecordingOptions,
    ) -> Result<NativePreparedSource, ImageError>;

    fn start(
        &self,
        _session_id: &str,
        _plan: &PipelinePlan,
        _output: &Path,
    ) -> Result<(), ImageError> {
        Err(backend_unavailable())
    }

    fn pause(&self, _session_id: &str) -> Result<(), ImageError> {
        Err(backend_unavailable())
    }

    fn resume(&self, _session_id: &str) -> Result<(), ImageError> {
        Err(backend_unavailable())
    }

    fn stop(&self, _session_id: &str) -> Result<(), ImageError> {
        Err(backend_unavailable())
    }

    fn cancel(&self, _session_id: &str) -> Result<(), ImageError> {
        Err(backend_unavailable())
    }
}

pub struct NativeRecorder {
    backend: Arc<dyn NativeRecordingBackend>,
}

impl NativeRecorder {
    pub fn new(backend: Arc<dyn NativeRecordingBackend>) -> Self {
        Self { backend }
    }

    pub fn capabilities(&self) -> NativeRecordingCapabilities {
        self.backend.capabilities()
    }

    pub fn set_terminal_handler(&self, handler: NativeRecordingTerminalHandler) {
        self.backend.set_terminal_handler(handler);
    }

    pub fn prepare(
        &self,
        source: RecordingSource,
        options: RecordingOptions,
    ) -> Result<NativePreparedSource, ImageError> {
        let capabilities = self.backend.capabilities();
        if !capabilities.supported {
            return Err(recording_error(
                "IMAGE_RECORDING_UNAVAILABLE",
                "Native recording is unavailable",
            ));
        }
        if options.system_audio && !capabilities.system_audio_supported {
            return Err(recording_error(
                "IMAGE_RECORDING_SYSTEM_AUDIO_UNAVAILABLE",
                "System audio recording is unavailable",
            ));
        }
        if options.microphone && !capabilities.microphone_supported {
            return Err(recording_error(
                "IMAGE_RECORDING_MICROPHONE_UNAVAILABLE",
                "Microphone recording is unavailable",
            ));
        }
        if source == RecordingSource::Window && !capabilities.window_supported {
            return Err(recording_error(
                "IMAGE_RECORDING_WINDOW_UNAVAILABLE",
                "Window recording is unavailable",
            ));
        }
        self.backend.prepare(source, &options)
    }

    pub fn start(
        &self,
        session_id: &str,
        plan: &PipelinePlan,
        output: &Path,
    ) -> Result<(), ImageError> {
        self.backend.start(session_id, plan, output)
    }

    pub fn pause(&self, session_id: &str) -> Result<(), ImageError> {
        self.backend.pause(session_id)
    }

    pub fn resume(&self, session_id: &str) -> Result<(), ImageError> {
        self.backend.resume(session_id)
    }

    pub fn stop(&self, session_id: &str) -> Result<(), ImageError> {
        self.backend.stop(session_id)
    }

    pub fn cancel(&self, session_id: &str) -> Result<(), ImageError> {
        self.backend.cancel(session_id)
    }
}

pub struct UnavailableNativeBackend;

impl NativeRecordingBackend for UnavailableNativeBackend {
    fn capabilities(&self) -> NativeRecordingCapabilities {
        NativeRecordingCapabilities {
            supported: false,
            system_audio_supported: true,
            microphone_supported: true,
            window_supported: true,
        }
    }

    fn prepare(
        &self,
        _source: RecordingSource,
        _options: &RecordingOptions,
    ) -> Result<NativePreparedSource, ImageError> {
        Err(backend_unavailable())
    }
}

pub fn scaled_dimensions(width: u32, height: u32, resolution: &str) -> (u32, u32) {
    let max_height = match resolution {
        "1080" => 1_080,
        "720" => 720,
        _ => return (width, height),
    };
    if height == 0 || height <= max_height {
        return (width, height);
    }
    let scaled_width = ((u64::from(width) * u64::from(max_height) / u64::from(height)) as u32) & !1;
    (scaled_width.max(2), max_height)
}

pub fn normalize_region(
    source_width: u32,
    source_height: u32,
    region: Region,
) -> Result<Region, ImageError> {
    let width = region.width & !1;
    let height = region.height & !1;
    let right = region.x.checked_add(width).ok_or_else(region_error)?;
    let bottom = region.y.checked_add(height).ok_or_else(region_error)?;
    if width < 2 || height < 2 || right > source_width || bottom > source_height {
        return Err(region_error());
    }
    Ok(Region {
        width,
        height,
        ..region
    })
}

pub fn build_pipeline_plan(
    source_width: u32,
    source_height: u32,
    region: Region,
    resolution: &str,
    frame_rate: u32,
) -> Result<PipelinePlan, ImageError> {
    let region = normalize_region(source_width, source_height, region)?;
    let right = source_width - region.x - region.width;
    let bottom = source_height - region.y - region.height;
    let (target_width, target_height) = scaled_dimensions(region.width, region.height, resolution);
    let frame_rate = frame_rate.clamp(1, 60);
    let bitrate = if target_height <= 720 {
        4_000_000
    } else {
        8_000_000
    };
    let description = format!(
        "appsrc name=source ! videoconvert ! videocrop left={} right={right} top={} bottom={bottom} ! videoscale ! video/x-raw,width={target_width},height={target_height},framerate={frame_rate}/1,pixel-aspect-ratio=1/1 ! queue ! vp8enc deadline=1 cpu-used=8 threads=4 target-bitrate={bitrate} ! webmmux ! filesink name=sink",
        region.x, region.y
    );
    Ok(PipelinePlan {
        description,
        target_width,
        target_height,
        frame_rate,
        bitrate,
    })
}

fn region_error() -> ImageError {
    recording_error(
        "IMAGE_RECORDING_REGION_INVALID",
        "Recording region is invalid",
    )
}

fn recording_error(code: &'static str, message: &'static str) -> ImageError {
    ImageError::new(code, message)
}

fn backend_unavailable() -> ImageError {
    recording_error(
        "IMAGE_RECORDING_UNAVAILABLE",
        "Native recording is unavailable",
    )
}
