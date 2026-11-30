use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};

use crate::blob::BlobStore;
use crate::imaging::ocr::OcrEngine;
use crate::imaging::ImageProcessor;
use crate::protocol::{parse_request, ImageRequest};
use crate::resources::ResourceRegistry;
use crate::selections::{SelectionResolver, UnavailableSelections};
use crate::settings::SettingsStore;
use crate::ImageError;

pub struct ImageService {
    settings: Mutex<SettingsStore>,
    resources: Arc<ResourceRegistry>,
    blobs: BlobStore,
    processor: ImageProcessor,
}

impl ImageService {
    pub fn new(root: impl AsRef<Path>, generation: impl Into<String>) -> Result<Self, ImageError> {
        let root = root.as_ref();
        Self::with_processing_dependencies(root, generation, Arc::new(UnavailableSelections))
    }

    pub fn with_processing_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(root, generation, selections, None)
    }

    pub fn with_ocr_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        ocr: OcrEngine,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(root, generation, selections, Some(ocr))
    }

    fn with_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        ocr: Option<OcrEngine>,
    ) -> Result<Self, ImageError> {
        let root = root.as_ref();
        let resources = Arc::new(ResourceRegistry::new(root, generation)?);
        let blobs = BlobStore::new(root, resources.clone())?;
        let processor = match ocr {
            Some(ocr) => ImageProcessor::with_ocr(selections, resources.clone(), ocr),
            None => ImageProcessor::new(selections, resources.clone()),
        };
        Ok(Self {
            settings: Mutex::new(SettingsStore::open(root)?),
            resources,
            blobs,
            processor,
        })
    }

    pub fn request(&self, method: &str, params: Value) -> Result<Value, ImageError> {
        self.request_at(method, params, now_ms())
    }

    pub fn request_at(
        &self,
        method: &str,
        params: Value,
        now_ms: u64,
    ) -> Result<Value, ImageError> {
        let response = match parse_request(method, params)? {
            ImageRequest::BlobBegin(params) => {
                json!({ "sessionId": self.blobs.begin(params, now_ms)?.as_str() })
            }
            ImageRequest::BlobAppend(params) => {
                json!({ "bytesWritten": self.blobs.append(params, now_ms)? })
            }
            ImageRequest::BlobFinish(params) => to_value(self.blobs.finish(params, now_ms)?)?,
            ImageRequest::BlobCancel(params) => {
                self.blobs.cancel(&params.session_id)?;
                Value::Null
            }
            ImageRequest::CaptureShortcutGet(_) => {
                let settings = self.settings.lock().map_err(|_| service_error())?.get();
                shortcut_response(settings.capture_shortcut, "CommandOrControl+Shift+A")
            }
            ImageRequest::CaptureShortcutSet(params) => {
                let mut settings = self.settings.lock().map_err(|_| service_error())?;
                settings.set_capture_shortcut(&params.shortcut)?;
                shortcut_response(settings.get().capture_shortcut, "CommandOrControl+Shift+A")
            }
            ImageRequest::RecordingShortcutGet(_) => {
                let settings = self.settings.lock().map_err(|_| service_error())?.get();
                shortcut_response(settings.recording_shortcut, "CommandOrControl+Shift+R")
            }
            ImageRequest::RecordingShortcutSet(params) => {
                let mut settings = self.settings.lock().map_err(|_| service_error())?;
                settings.set_recording_shortcut(&params.shortcut)?;
                shortcut_response(
                    settings.get().recording_shortcut,
                    "CommandOrControl+Shift+R",
                )
            }
            ImageRequest::Compress(params) => to_value(self.processor.compress(params)?)?,
            ImageRequest::Convert(params) => to_value(self.processor.convert(params)?)?,
            ImageRequest::ExifRead(params) => to_value(self.processor.read_exif(params)?)?,
            ImageRequest::ExifStrip(params) => to_value(self.processor.strip_exif(params)?)?,
            ImageRequest::FilePreview(params) => to_value(self.processor.preview(params, now_ms)?)?,
            ImageRequest::OutputWrite(params) => {
                to_value(self.processor.write_output(params, now_ms)?)?
            }
            ImageRequest::OcrRun(params) => to_value(self.processor.run_ocr(params)?)?,
            ImageRequest::CaptureCapabilities(_)
            | ImageRequest::CapturePrepare(_)
            | ImageRequest::CaptureCommit(_)
            | ImageRequest::CaptureOcr(_)
            | ImageRequest::CapturePin(_)
            | ImageRequest::ClipboardCopy(_) => {
                return Err(ImageError::new(
                    "IMAGE_CAPTURE_NOT_IMPLEMENTED",
                    "Image capture is not implemented",
                ))
            }
            ImageRequest::RecordingCapabilities(_)
            | ImageRequest::RecordingPrepare(_)
            | ImageRequest::RecordingStart(_)
            | ImageRequest::RecordingPause(_)
            | ImageRequest::RecordingResume(_)
            | ImageRequest::RecordingStop(_)
            | ImageRequest::RecordingCancel(_)
            | ImageRequest::RecordingFileBegin(_)
            | ImageRequest::RecordingFileAppend(_)
            | ImageRequest::RecordingFileFinish(_)
            | ImageRequest::RecordingFileCancel(_)
            | ImageRequest::RecordingSave(_)
            | ImageRequest::RecordingDiscard(_) => {
                return Err(ImageError::new(
                    "IMAGE_RECORDING_NOT_IMPLEMENTED",
                    "Image recording is not implemented",
                ))
            }
        };
        Ok(response)
    }

    pub fn resources(&self) -> &Arc<ResourceRegistry> {
        &self.resources
    }
}

fn shortcut_response(shortcut: String, default_shortcut: &str) -> Value {
    json!({
        "shortcut": shortcut,
        "defaultShortcut": default_shortcut,
        "unavailableReason": Value::Null,
        "systemShortcutCommand": Value::Null,
        "registrationError": Value::Null
    })
}

fn to_value<T: Serialize>(value: T) -> Result<Value, ImageError> {
    serde_json::to_value(value).map_err(|_| service_error())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

fn service_error() -> ImageError {
    ImageError::new("IMAGE_SERVICE_FAILED", "Image service operation failed")
}
