use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};

use crate::blob::BlobStore;
use crate::events::EventQueue;
use crate::imaging::capture::{CaptureBackend, CaptureEngine};
use crate::imaging::clipboard::ClipboardWriter;
use crate::imaging::ocr::OcrEngine;
use crate::imaging::ImageProcessor;
use crate::protocol::{parse_request, ImageRequest};
use crate::resources::ResourceRegistry;
use crate::selections::{SelectionResolver, UnavailableSelections};
use crate::settings::SettingsStore;
use crate::shortcuts::{self, ShortcutEnvironment};
use crate::ImageError;

pub struct ImageService {
    settings: Mutex<SettingsStore>,
    resources: Arc<ResourceRegistry>,
    blobs: BlobStore,
    processor: ImageProcessor,
    capture: Option<CaptureEngine>,
    events: Arc<EventQueue>,
    shortcut_environment: ShortcutEnvironment,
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
        Self::with_dependencies(
            root,
            generation,
            selections,
            None,
            None,
            ShortcutEnvironment::default(),
        )
    }

    pub fn with_ocr_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        ocr: OcrEngine,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(
            root,
            generation,
            selections,
            Some(ocr),
            None,
            ShortcutEnvironment::default(),
        )
    }

    pub fn with_capture_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        backend: Arc<dyn CaptureBackend>,
        clipboard: Arc<dyn ClipboardWriter>,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(
            root,
            generation,
            selections,
            None,
            Some((backend, clipboard)),
            ShortcutEnvironment::default(),
        )
    }

    pub fn with_capture_and_ocr_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        backend: Arc<dyn CaptureBackend>,
        clipboard: Arc<dyn ClipboardWriter>,
        ocr: OcrEngine,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(
            root,
            generation,
            selections,
            Some(ocr),
            Some((backend, clipboard)),
            ShortcutEnvironment::default(),
        )
    }

    pub fn with_shortcut_environment(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        shortcut_environment: ShortcutEnvironment,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(
            root,
            generation,
            Arc::new(UnavailableSelections),
            None,
            None,
            shortcut_environment,
        )
    }

    fn with_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        ocr: Option<OcrEngine>,
        capture_dependencies: Option<(Arc<dyn CaptureBackend>, Arc<dyn ClipboardWriter>)>,
        shortcut_environment: ShortcutEnvironment,
    ) -> Result<Self, ImageError> {
        let root = root.as_ref();
        let resources = Arc::new(ResourceRegistry::new(root, generation)?);
        let blobs = BlobStore::new(root, resources.clone())?;
        let events = Arc::new(EventQueue::default());
        let processor = match ocr {
            Some(ocr) => ImageProcessor::with_ocr(selections, resources.clone(), ocr),
            None => ImageProcessor::new(selections, resources.clone()),
        };
        let capture = capture_dependencies.map(|(backend, clipboard)| {
            CaptureEngine::new(backend, clipboard, resources.clone(), events.clone())
        });
        let settings = SettingsStore::open(root)?;
        shortcuts::validate_pair(&settings.get())?;
        Ok(Self {
            settings: Mutex::new(settings),
            resources,
            blobs,
            processor,
            capture,
            events,
            shortcut_environment,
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
                shortcuts::response(
                    settings.capture_shortcut,
                    "CommandOrControl+Shift+A",
                    &self.shortcut_environment,
                )
            }
            ImageRequest::CaptureShortcutSet(params) => {
                let mut settings = self.settings.lock().map_err(|_| service_error())?;
                let mut next = settings.get();
                next.capture_shortcut = params.shortcut;
                shortcuts::validate_pair(&next)?;
                settings.replace(next.clone())?;
                self.events.emit(shortcuts::sync_event(&next))?;
                shortcuts::response(
                    next.capture_shortcut,
                    "CommandOrControl+Shift+A",
                    &self.shortcut_environment,
                )
            }
            ImageRequest::RecordingShortcutGet(_) => {
                let settings = self.settings.lock().map_err(|_| service_error())?.get();
                shortcuts::response(
                    settings.recording_shortcut,
                    "CommandOrControl+Shift+R",
                    &self.shortcut_environment,
                )
            }
            ImageRequest::RecordingShortcutSet(params) => {
                let mut settings = self.settings.lock().map_err(|_| service_error())?;
                let mut next = settings.get();
                next.recording_shortcut = params.shortcut;
                shortcuts::validate_pair(&next)?;
                settings.replace(next.clone())?;
                self.events.emit(shortcuts::sync_event(&next))?;
                shortcuts::response(
                    next.recording_shortcut,
                    "CommandOrControl+Shift+R",
                    &self.shortcut_environment,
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
            ImageRequest::CaptureCapabilities(_) => json!({
                "screenshot": self.capture.is_some(),
                "ocr": self.processor.ocr_available()
            }),
            ImageRequest::CapturePrepare(params) => {
                to_value(self.capture()?.prepare(params.mode, now_ms)?)?
            }
            ImageRequest::CaptureCommit(params) => {
                to_value(self.capture()?.commit(&params.resource_id, now_ms)?)?
            }
            ImageRequest::CaptureOcr(params) => to_value(self.processor.run_ocr_resource(
                &params.resource_id,
                "eng+chi_sim",
                now_ms,
            )?)?,
            ImageRequest::CapturePin(params) => {
                self.capture()?.pin(&params.resource_id, now_ms)?;
                Value::Null
            }
            ImageRequest::ClipboardCopy(params) => {
                self.capture()?
                    .copy_to_clipboard(&params.resource_id, now_ms)?;
                Value::Null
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

    pub fn take_events(&self) -> Result<Vec<Value>, ImageError> {
        self.events.take()
    }

    pub fn emit_handshake_events(&self) -> Result<(), ImageError> {
        let settings = self.settings.lock().map_err(|_| service_error())?.get();
        self.events.emit(shortcuts::sync_event(&settings))
    }

    fn capture(&self) -> Result<&CaptureEngine, ImageError> {
        self.capture.as_ref().ok_or_else(|| {
            ImageError::new(
                "IMAGE_CAPTURE_NOT_IMPLEMENTED",
                "Image capture is not implemented",
            )
        })
    }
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
