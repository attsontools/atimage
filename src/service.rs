use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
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
use crate::recording::chunks::RecordingChunkStore;
use crate::recording::engine::RecordingEngine;
use crate::recording::native::NativeRecordingBackend;
#[cfg(not(target_os = "linux"))]
use crate::recording::native::UnavailableNativeBackend;
use crate::resources::ResourceRegistry;
use crate::selections::{SelectionResolver, UnavailableSelections};
use crate::settings::{ImageSettings, SettingsStore};
use crate::shortcuts::{self, ShortcutEnvironment};
use crate::transport::{
    ShortcutAcknowledgement, ShortcutAcknowledgementResult, ShortcutRegistrationFailure,
    ShortcutSnapshot,
};
use crate::ImageError;

pub struct ImageService {
    lifecycle: RwLock<bool>,
    permission_refresh_pending: AtomicBool,
    settings: Mutex<ServiceSettings>,
    resources: Arc<ResourceRegistry>,
    blobs: BlobStore,
    processor: ImageProcessor,
    selections: Arc<dyn SelectionResolver>,
    capture: Option<CaptureEngine>,
    events: Arc<EventQueue>,
    shortcut_environment: ShortcutEnvironment,
    recording_gate: Mutex<bool>,
    recording_chunks: RecordingChunkStore,
    recording: RecordingEngine,
}

struct ServiceSettings {
    store: SettingsStore,
    revision: u64,
    registration_error: Option<ShortcutRegistrationFailure>,
    failed_revision: Option<u64>,
}

impl ServiceSettings {
    fn get(&self) -> ImageSettings {
        self.store.get()
    }
    fn replace(&mut self, next: ImageSettings) -> Result<(), ImageError> {
        self.store.replace(next)?;
        self.revision += 1;
        self.registration_error = None;
        self.failed_revision = None;
        Ok(())
    }
    fn snapshot(&self) -> ShortcutSnapshot {
        ShortcutSnapshot {
            revision: self.revision,
            desired: self.get(),
            registration_error: self.registration_error,
        }
    }
    fn response(&self, capture: bool, environment: &ShortcutEnvironment) -> Value {
        let pair = self.get();
        let mut response = if capture {
            shortcuts::response(
                pair.capture_shortcut,
                "CommandOrControl+Shift+A",
                environment,
            )
        } else {
            shortcuts::response(
                pair.recording_shortcut,
                "CommandOrControl+Shift+R",
                environment,
            )
        };
        response["registrationError"] = json!(self
            .registration_error
            .map(ShortcutRegistrationFailure::message));
        response
    }
}

impl ImageService {
    pub fn with_system_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
    ) -> Result<Self, ImageError> {
        let root = root.as_ref();
        Self::with_dependencies(
            root,
            generation,
            Arc::new(crate::selections::DialogSelections::default()),
            crate::imaging::packaged_runtime::for_current_executable().map(|runtime| {
                OcrEngine::new(runtime, Arc::new(crate::imaging::ocr::SystemOcrRunner))
            }),
            Some((
                Arc::new(crate::imaging::capture::SystemCaptureBackend::new(root)?),
                Arc::new(crate::imaging::clipboard::SystemClipboardWriter),
            )),
            None,
            if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
                ShortcutEnvironment::wayland()
            } else {
                ShortcutEnvironment::default()
            },
        )
    }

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
            None,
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
            None,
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
            None,
            shortcut_environment,
        )
    }

    pub fn with_recording_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        backend: Arc<dyn NativeRecordingBackend>,
    ) -> Result<Self, ImageError> {
        Self::with_dependencies(
            root,
            generation,
            selections,
            None,
            None,
            Some(backend),
            ShortcutEnvironment::default(),
        )
    }

    fn with_dependencies(
        root: impl AsRef<Path>,
        generation: impl Into<String>,
        selections: Arc<dyn SelectionResolver>,
        ocr: Option<OcrEngine>,
        capture_dependencies: Option<(Arc<dyn CaptureBackend>, Arc<dyn ClipboardWriter>)>,
        recording_backend: Option<Arc<dyn NativeRecordingBackend>>,
        shortcut_environment: ShortcutEnvironment,
    ) -> Result<Self, ImageError> {
        let root = root.as_ref();
        let resources = Arc::new(ResourceRegistry::new(root, generation)?);
        let blobs = BlobStore::new(root, resources.clone())?;
        let recording_chunks = RecordingChunkStore::new(root, resources.clone())?;
        let events = Arc::new(EventQueue::default());
        let recording = RecordingEngine::new(
            recording_backend.unwrap_or_else(default_recording_backend),
            resources.clone(),
            events.clone(),
        );
        let processor = match ocr {
            Some(ocr) => ImageProcessor::with_ocr(selections.clone(), resources.clone(), ocr),
            None => ImageProcessor::new(selections.clone(), resources.clone()),
        };
        let capture = capture_dependencies.map(|(backend, clipboard)| {
            CaptureEngine::new(backend, clipboard, resources.clone(), events.clone())
        });
        let settings = SettingsStore::open(root)?;
        shortcuts::validate_pair(&settings.get())?;
        Ok(Self {
            lifecycle: RwLock::new(false),
            permission_refresh_pending: AtomicBool::new(false),
            settings: Mutex::new(ServiceSettings {
                store: settings,
                revision: 0,
                registration_error: None,
                failed_revision: None,
            }),
            resources,
            blobs,
            processor,
            selections,
            capture,
            events,
            shortcut_environment,
            recording_gate: Mutex::new(false),
            recording_chunks,
            recording,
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
        let stopped = self.lifecycle.read().map_err(|_| service_error())?;
        if *stopped {
            return Err(ImageError::new(
                "IMAGE_SERVICE_STOPPED",
                "Image service has stopped",
            ));
        }
        let request = parse_request(method, params)?;
        let _recording_guard = if method.starts_with("image.recording.") {
            let guard = self.recording_gate.lock().map_err(|_| service_error())?;
            if *guard {
                return Err(recording_state_error());
            }
            Some(guard)
        } else {
            None
        };
        let response = match request {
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
            ImageRequest::CaptureShortcutGet(_) => self
                .settings
                .lock()
                .map_err(|_| service_error())?
                .response(true, &self.shortcut_environment),
            ImageRequest::CaptureShortcutSet(params) => {
                let mut settings = self.settings.lock().map_err(|_| service_error())?;
                let mut next = settings.get();
                next.capture_shortcut = params.shortcut;
                shortcuts::validate_pair(&next)?;
                settings.replace(next.clone())?;
                self.events.emit(shortcuts::sync_event(&next))?;
                settings.response(true, &self.shortcut_environment)
            }
            ImageRequest::RecordingShortcutGet(_) => self
                .settings
                .lock()
                .map_err(|_| service_error())?
                .response(false, &self.shortcut_environment),
            ImageRequest::RecordingShortcutSet(params) => {
                let mut settings = self.settings.lock().map_err(|_| service_error())?;
                let mut next = settings.get();
                next.recording_shortcut = params.shortcut;
                shortcuts::validate_pair(&next)?;
                settings.replace(next.clone())?;
                self.events.emit(shortcuts::sync_event(&next))?;
                settings.response(false, &self.shortcut_environment)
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
                let result = self.capture()?.prepare(params.mode, now_ms);
                if result
                    .as_ref()
                    .is_err_and(|error| error.code == "IMAGE_CAPTURE_PERMISSION_REQUIRED")
                {
                    self.permission_refresh_pending
                        .store(true, Ordering::Release);
                } else if result.is_ok() {
                    self.permission_refresh_pending
                        .store(false, Ordering::Release);
                }
                to_value(result?)?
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
            ImageRequest::RecordingFileBegin(params) => {
                if self.recording.has_active()? {
                    return Err(recording_active_error());
                }
                json!({ "sessionId": self.recording_chunks.begin(params)? })
            }
            ImageRequest::RecordingFileAppend(params) => {
                json!({ "bytesWritten": self.recording_chunks.append(params)? })
            }
            ImageRequest::RecordingFileFinish(params) => {
                let resource = self.recording_chunks.finish(params, now_ms)?;
                self.recording.complete_external(resource.clone())?;
                to_value(resource)?
            }
            ImageRequest::RecordingFileCancel(params) => {
                self.recording_chunks.cancel(&params.session_id)?;
                Value::Null
            }
            ImageRequest::RecordingCapabilities(_) => to_value(self.recording.capabilities())?,
            ImageRequest::RecordingPrepare(params) => {
                if self.recording_chunks.has_active()? {
                    return Err(recording_active_error());
                }
                to_value(self.recording.prepare(params, now_ms)?)?
            }
            ImageRequest::RecordingStart(params) => {
                self.recording.start(params)?;
                Value::Null
            }
            ImageRequest::RecordingPause(params) => {
                self.recording.pause(params)?;
                Value::Null
            }
            ImageRequest::RecordingResume(params) => {
                self.recording.resume(params)?;
                Value::Null
            }
            ImageRequest::RecordingStop(params) => to_value(self.recording.stop(params, now_ms)?)?,
            ImageRequest::RecordingCancel(params) => {
                self.recording.cancel(params)?;
                Value::Null
            }
            ImageRequest::RecordingSave(params) => {
                self.recording
                    .validate_resource(&params.resource_id, now_ms)?;
                to_value(self.processor.write_output(params, now_ms)?)?
            }
            ImageRequest::RecordingDiscard(params) => {
                self.recording.discard(params, now_ms)?;
                Value::Null
            }
        };
        Ok(response)
    }

    pub fn shortcut_state(&self) -> Result<ShortcutSnapshot, ImageError> {
        Ok(self
            .settings
            .lock()
            .map_err(|_| service_error())?
            .snapshot())
    }

    pub fn acknowledge_shortcuts(
        &self,
        acknowledgement: ShortcutAcknowledgement,
    ) -> Result<ShortcutAcknowledgementResult, ImageError> {
        let mut settings = self.settings.lock().map_err(|_| service_error())?;
        if acknowledgement.revision != settings.revision
            || acknowledgement.desired != settings.get()
        {
            return Ok(ShortcutAcknowledgementResult {
                applied: false,
                state: settings.snapshot(),
            });
        }
        let valid = match acknowledgement.error {
            None => acknowledgement.installed.as_ref() == Some(&acknowledgement.desired),
            Some(ShortcutRegistrationFailure::RegistrationFailed) => true,
            Some(_) => acknowledgement.installed.is_none(),
        };
        if !valid {
            return Err(ImageError::new(
                "IMAGE_SHORTCUT_ACK_INVALID",
                "Invalid shortcut acknowledgement",
            ));
        }
        if let Some(error) = acknowledgement.error {
            settings.failed_revision = Some(acknowledgement.revision);
            if let Some(installed) = acknowledgement.installed {
                crate::settings::validate_shortcut(&installed.capture_shortcut)?;
                crate::settings::validate_shortcut(&installed.recording_shortcut)?;
                shortcuts::validate_pair(&installed)?;
                if installed != settings.get() {
                    settings.store.replace(installed.clone())?;
                    settings.revision += 1;
                    settings.registration_error = Some(error);
                    self.events.emit(shortcuts::sync_event(&installed))?;
                }
            }
            settings.registration_error = Some(error);
        } else if settings.failed_revision == Some(settings.revision) {
            settings.registration_error = None;
            settings.failed_revision = None;
        }
        Ok(ShortcutAcknowledgementResult {
            applied: true,
            state: settings.snapshot(),
        })
    }

    pub fn grant_selection(
        &self,
        kind: &str,
        path: std::path::PathBuf,
    ) -> Result<String, ImageError> {
        let stopped = self.lifecycle.read().map_err(|_| service_error())?;
        if *stopped {
            return Err(ImageError::new(
                "IMAGE_SERVICE_STOPPED",
                "Image service has stopped",
            ));
        }
        self.selections.grant(kind, path)
    }

    pub fn resource_descriptor(&self, id: &str) -> Result<Value, ImageError> {
        let descriptor = self
            .resources
            .resolve_current(&id.to_string().into(), now_ms())?;
        Ok(
            json!({"resourceId":id,"path":descriptor.path,"mime":descriptor.mime,"byteLength":descriptor.byte_length,"generation":descriptor.generation,"expiresAtMs":descriptor.expires_at_ms}),
        )
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    pub fn shutdown(&self) -> Result<(), ImageError> {
        let mut stopped = self.lifecycle.write().map_err(|_| service_error())?;
        if *stopped {
            return Ok(());
        }
        *stopped = true;
        self.cleanup()
    }

    pub(crate) fn retire_for_permission_refresh(&self) -> Result<bool, ImageError> {
        if !self.permission_refresh_pending.load(Ordering::Acquire) {
            return Ok(false);
        }
        let Ok(mut stopped) = self.lifecycle.try_write() else {
            return Ok(false);
        };
        if *stopped || !self.permission_refresh_pending.load(Ordering::Acquire) {
            return Ok(false);
        }
        if self.recording.has_active()?
            || self.recording_chunks.has_active()?
            || self.blobs.has_active()?
            || self.resources.has_entries(now_ms())?
            || self.selections.has_pending()?
        {
            return Ok(false);
        }
        // CoreGraphics caches denied permission in the process, which outlives the desktop client.
        *stopped = true;
        self.cleanup()?;
        Ok(true)
    }

    fn cleanup(&self) -> Result<(), ImageError> {
        let recording = self.shutdown_recording();
        let blobs = self.blobs.shutdown();
        let resources = self.resources.shutdown();
        let shortcuts = self
            .events
            .emit(json!({"type":"host.shortcuts.sync", "entries":[]}));
        recording.and(blobs).and(resources).and(shortcuts)
    }

    pub fn resources(&self) -> &Arc<ResourceRegistry> {
        &self.resources
    }

    pub fn take_events(&self) -> Result<Vec<Value>, ImageError> {
        self.events.take()
    }

    pub fn emit_handshake_events(&self) -> Result<(), ImageError> {
        self.publish_shortcut_snapshot(|settings| {
            self.events.emit(shortcuts::sync_event(settings))
        })?;
        self.recording.replay_completed()
    }

    fn publish_shortcut_snapshot(
        &self,
        publish: impl FnOnce(&crate::settings::ImageSettings) -> Result<(), ImageError>,
    ) -> Result<(), ImageError> {
        let settings = self.settings.lock().map_err(|_| service_error())?;
        publish(&settings.get())
    }

    pub fn shutdown_recording(&self) -> Result<(), ImageError> {
        let mut closed = self.recording_gate.lock().map_err(|_| service_error())?;
        if *closed {
            return Ok(());
        }
        *closed = true;
        for session_id in self.recording_chunks.shutdown()? {
            self.recording.interrupt_external(&session_id)?;
        }
        self.recording.shutdown()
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

fn recording_active_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_ACTIVE",
        "Another recording is already active",
    )
}

fn recording_state_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_STATE_INVALID",
        "Recording state transition is invalid",
    )
}

#[cfg(target_os = "linux")]
fn default_recording_backend() -> Arc<dyn NativeRecordingBackend> {
    Arc::new(crate::recording::native::LinuxNativeBackend::default())
}

#[cfg(not(target_os = "linux"))]
fn default_recording_backend() -> Arc<dyn NativeRecordingBackend> {
    Arc::new(UnavailableNativeBackend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_snapshot_cannot_publish_older_shortcuts_after_a_new_setting() {
        let root = tempfile::tempdir().unwrap();
        let service = Arc::new(ImageService::new(root.path(), "g").unwrap());
        let (captured_tx, captured_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let snapshot_service = service.clone();
        let snapshot = std::thread::spawn(move || {
            snapshot_service
                .publish_shortcut_snapshot(|settings| {
                    captured_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    snapshot_service
                        .events
                        .emit(shortcuts::sync_event(settings))
                })
                .unwrap()
        });
        captured_rx.recv().unwrap();
        let can_update = service.settings.try_lock().is_ok();
        if can_update {
            service
                .request(
                    "image.capture.shortcut.set",
                    json!({"shortcut":"Alt+Shift+C"}),
                )
                .unwrap();
        }
        release_tx.send(()).unwrap();
        snapshot.join().unwrap();
        if !can_update {
            service
                .request(
                    "image.capture.shortcut.set",
                    json!({"shortcut":"Alt+Shift+C"}),
                )
                .unwrap();
        }
        let events = service.take_events().unwrap();
        assert_eq!(
            events.last().unwrap()["entries"][0]["accelerator"],
            "Alt+Shift+C"
        );
    }
}
