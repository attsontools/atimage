use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::{ImageFormat, ImageReader};
use serde::Serialize;
use serde_json::json;

use super::clipboard::{decode_png, ClipboardWriter};
use super::windows::{normalize_windows, RawWindow, WindowRect};
use crate::events::EventQueue;
use crate::models::{ImageMime, PublicResource, ResourceId};
use crate::protocol::CaptureMode;
use crate::resources::ResourceRegistry;
use crate::ImageError;

const RESOURCE_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_DIMENSION: u32 = 32_768;
const MAX_PIXELS: u64 = 100_000_000;

#[derive(Debug, Clone)]
pub struct CaptureMonitor {
    pub id: String,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_area_height: u32,
    pub scale_factor: f64,
    pub covers_system_ui: bool,
}

#[derive(Debug, Clone)]
pub enum CaptureBackendError {
    Cancelled,
    PermissionRequired,
    Failed(String),
}

pub trait CaptureBackend: Send + Sync {
    fn ensure_access(&self) -> Result<(), CaptureBackendError> {
        Ok(())
    }
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError>;
    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError>;
    fn capture_monitor(&self, monitor: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError>;
    fn windows(&self, scale_factor: f64) -> Result<Vec<RawWindow>, CaptureBackendError>;
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePrepareResponse {
    #[serde(flatten)]
    pub resource: PublicResource,
    pub screen_x: f64,
    pub screen_y: f64,
    pub screen_width: f64,
    pub screen_height: f64,
    pub usable_height: f64,
    pub covers_system_ui: bool,
    pub scale_factor: f64,
    pub windows: Vec<WindowRect>,
}

pub struct CaptureEngine {
    backend: Arc<dyn CaptureBackend>,
    clipboard: Arc<dyn ClipboardWriter>,
    resources: Arc<ResourceRegistry>,
    events: Arc<EventQueue>,
    active_resource: Mutex<Option<ResourceId>>,
}

impl CaptureEngine {
    pub fn new(
        backend: Arc<dyn CaptureBackend>,
        clipboard: Arc<dyn ClipboardWriter>,
        resources: Arc<ResourceRegistry>,
        events: Arc<EventQueue>,
    ) -> Self {
        Self {
            backend,
            clipboard,
            resources,
            events,
            active_resource: Mutex::new(None),
        }
    }

    pub fn prepare(
        &self,
        mode: CaptureMode,
        now_ms: u64,
    ) -> Result<CapturePrepareResponse, ImageError> {
        if mode != CaptureMode::Screenshot {
            return Err(ImageError::new(
                "IMAGE_CAPTURE_MODE_UNAVAILABLE",
                "Capture mode is unavailable",
            ));
        }
        let result = self.prepare_screenshot(now_ms);
        if let Err(error) = &result {
            let _ = self.events.emit(json!({
                "type": "image.capture.failed",
                "code": error.code,
                "message": error.message
            }));
        }
        result
    }

    fn prepare_screenshot(&self, now_ms: u64) -> Result<CapturePrepareResponse, ImageError> {
        self.backend.ensure_access().map_err(map_backend_error)?;
        self.backend
            .wait_for_overlay_hidden()
            .map_err(map_backend_error)?;
        let monitors = self.backend.monitors().map_err(map_backend_error)?;
        let monitor = monitors
            .iter()
            .find(|monitor| monitor.primary)
            .or_else(|| monitors.first())
            .ok_or_else(capture_error)?;
        validate_monitor(monitor)?;
        let bytes = self
            .backend
            .capture_monitor(monitor)
            .map_err(map_backend_error)?;
        let (width, height) = validate_png(&bytes)?;
        let windows = normalize_windows(
            self.backend
                .windows(monitor.scale_factor)
                .map_err(map_backend_error)?,
            monitor.scale_factor,
        );
        let resource = self.register_png(&bytes, width, height, now_ms)?;
        let previous = self
            .active_resource
            .lock()
            .map_err(|_| capture_error())?
            .replace(resource.resource_id.clone());
        if let Some(previous) = previous {
            self.resources.release(&previous)?;
            self.events.emit(json!({
                "type": "image.resource.release",
                "resourceId": previous
            }))?;
        }
        let scale = monitor.scale_factor;
        Ok(CapturePrepareResponse {
            resource,
            screen_x: f64::from(monitor.x) / scale,
            screen_y: f64::from(monitor.y) / scale,
            screen_width: f64::from(monitor.width) / scale,
            screen_height: f64::from(monitor.height) / scale,
            usable_height: f64::from(monitor.work_area_height.min(monitor.height)) / scale,
            covers_system_ui: monitor.covers_system_ui,
            scale_factor: scale,
            windows,
        })
    }

    pub fn commit(
        &self,
        resource_id: &ResourceId,
        now_ms: u64,
    ) -> Result<PublicResource, ImageError> {
        let descriptor = self.resources.resolve_current(resource_id, now_ms)?;
        let image = decode_png(&descriptor)?;
        self.clipboard.write(image).map_err(|_| {
            ImageError::new(
                "IMAGE_CLIPBOARD_FAILED",
                "Unable to write image to the clipboard",
            )
        })?;
        Ok(public_resource(resource_id.clone(), &descriptor))
    }

    pub fn copy_to_clipboard(
        &self,
        resource_id: &ResourceId,
        now_ms: u64,
    ) -> Result<(), ImageError> {
        self.commit(resource_id, now_ms).map(|_| ())
    }

    pub fn pin(&self, resource_id: &ResourceId, now_ms: u64) -> Result<(), ImageError> {
        let descriptor = self.resources.resolve_current(resource_id, now_ms)?;
        decode_png(&descriptor)?;
        self.events.emit(json!({
            "type": "host.ui.open",
            "windowId": "pin",
            "payload": { "resourceId": resource_id }
        }))
    }

    fn register_png(
        &self,
        bytes: &[u8],
        width: u32,
        height: u32,
        now_ms: u64,
    ) -> Result<PublicResource, ImageError> {
        let path = self
            .resources
            .resource_root()
            .join(format!("{}.png", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .map_err(|_| capture_error())?;
            file.write_all(bytes).map_err(|_| capture_error())?;
            file.sync_all().map_err(|_| capture_error())?;
            self.resources.register_with_dimensions(
                &path,
                ImageMime::Png,
                width,
                height,
                now_ms,
                RESOURCE_TTL,
            )
        })();
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }
}

fn validate_monitor(monitor: &CaptureMonitor) -> Result<(), ImageError> {
    let pixels = u64::from(monitor.width) * u64::from(monitor.height);
    if !monitor.scale_factor.is_finite()
        || monitor.scale_factor <= 0.0
        || monitor.width == 0
        || monitor.height == 0
        || monitor.width > MAX_DIMENSION
        || monitor.height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(capture_error());
    }
    Ok(())
}

fn validate_png(bytes: &[u8]) -> Result<(u32, u32), ImageError> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(capture_error());
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| capture_error())?;
    if reader.format() != Some(ImageFormat::Png) {
        return Err(capture_error());
    }
    let (width, height) = reader.into_dimensions().map_err(|_| capture_error())?;
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(capture_error());
    }
    image::load_from_memory_with_format(bytes, ImageFormat::Png).map_err(|_| capture_error())?;
    Ok((width, height))
}

fn public_resource(
    resource_id: ResourceId,
    descriptor: &crate::resources::ResourceDescriptor,
) -> PublicResource {
    PublicResource {
        resource_id,
        mime: descriptor.mime,
        byte_length: descriptor.byte_length,
        width: descriptor.width,
        height: descriptor.height,
    }
}

fn map_backend_error(error: CaptureBackendError) -> ImageError {
    match error {
        CaptureBackendError::Cancelled => {
            ImageError::new("IMAGE_CAPTURE_CANCELLED", "Image capture was cancelled")
        }
        CaptureBackendError::PermissionRequired => ImageError::new(
            "IMAGE_CAPTURE_PERMISSION_REQUIRED",
            "Screen capture permission is required",
        ),
        CaptureBackendError::Failed(_) => capture_error(),
    }
}

fn capture_error() -> ImageError {
    ImageError::new("IMAGE_CAPTURE_FAILED", "Unable to capture the screen")
}

pub struct SystemCaptureBackend {
    work_root: PathBuf,
}

impl SystemCaptureBackend {
    pub fn new(work_root: impl AsRef<Path>) -> Result<Self, ImageError> {
        let work_root = work_root.as_ref().join("capture-work");
        fs::create_dir_all(&work_root).map_err(|_| capture_error())?;
        Ok(Self { work_root })
    }
}

#[cfg(target_os = "macos")]
impl CaptureBackend for SystemCaptureBackend {
    fn ensure_access(&self) -> Result<(), CaptureBackendError> {
        let access = core_graphics::access::ScreenCaptureAccess;
        if access.preflight() || access.request() {
            Ok(())
        } else {
            Err(CaptureBackendError::PermissionRequired)
        }
    }

    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        std::thread::sleep(Duration::from_millis(120));
        Ok(())
    }

    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        use core_graphics::display::CGDisplay;

        let displays = CGDisplay::active_displays()
            .map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
        Ok(displays
            .into_iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let display = CGDisplay::new(id);
                let bounds = display.bounds();
                let width = u32::try_from(display.pixels_wide()).ok()?;
                let height = u32::try_from(display.pixels_high()).ok()?;
                if bounds.size.width <= 0.0 || width == 0 || height == 0 {
                    return None;
                }
                let scale = f64::from(width) / bounds.size.width;
                Some(CaptureMonitor {
                    id: (index + 1).to_string(),
                    primary: display.is_main(),
                    x: (bounds.origin.x * scale).round() as i32,
                    y: (bounds.origin.y * scale).round() as i32,
                    width,
                    height,
                    work_area_height: height,
                    scale_factor: scale,
                    covers_system_ui: true,
                })
            })
            .collect())
    }

    fn capture_monitor(&self, monitor: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        let path = self.work_root.join(format!("{}.png", uuid::Uuid::new_v4()));
        let result = (|| {
            let status = Command::new("/usr/sbin/screencapture")
                .arg("-x")
                .arg("-t")
                .arg("png")
                .arg("-D")
                .arg(&monitor.id)
                .arg(&path)
                .status()
                .map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
            if !status.success() {
                return Err(CaptureBackendError::Cancelled);
            }
            fs::read(&path).map_err(|error| CaptureBackendError::Failed(error.to_string()))
        })();
        let _ = fs::remove_file(path);
        result
    }

    fn windows(&self, scale_factor: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        Ok(super::windows::system_windows(scale_factor))
    }
}

#[cfg(not(target_os = "macos"))]
impl CaptureBackend for SystemCaptureBackend {
    fn wait_for_overlay_hidden(&self) -> Result<(), CaptureBackendError> {
        std::thread::sleep(Duration::from_millis(120));
        Ok(())
    }

    fn monitors(&self) -> Result<Vec<CaptureMonitor>, CaptureBackendError> {
        use xcap::Monitor;

        let monitors =
            Monitor::all().map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
        monitors
            .into_iter()
            .enumerate()
            .map(|(index, monitor)| {
                Ok(CaptureMonitor {
                    id: index.to_string(),
                    primary: monitor.is_primary().unwrap_or(false),
                    x: monitor.x().map_err(platform_error)?,
                    y: monitor.y().map_err(platform_error)?,
                    width: monitor.width().map_err(platform_error)?,
                    height: monitor.height().map_err(platform_error)?,
                    work_area_height: monitor.height().map_err(platform_error)?,
                    scale_factor: monitor.scale_factor().unwrap_or(1.0) as f64,
                    covers_system_ui: false,
                })
            })
            .collect()
    }

    fn capture_monitor(&self, monitor: &CaptureMonitor) -> Result<Vec<u8>, CaptureBackendError> {
        use xcap::Monitor;

        let monitors =
            Monitor::all().map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
        let index = monitor
            .id
            .parse::<usize>()
            .map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
        let image = monitors
            .get(index)
            .ok_or_else(|| CaptureBackendError::Failed("monitor unavailable".into()))?
            .capture_image()
            .map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut output, ImageFormat::Png)
            .map_err(|error| CaptureBackendError::Failed(error.to_string()))?;
        Ok(output.into_inner())
    }

    fn windows(&self, scale_factor: f64) -> Result<Vec<RawWindow>, CaptureBackendError> {
        Ok(super::windows::system_windows(scale_factor))
    }
}

#[cfg(not(target_os = "macos"))]
fn platform_error(error: impl std::fmt::Display) -> CaptureBackendError {
    CaptureBackendError::Failed(error.to_string())
}
