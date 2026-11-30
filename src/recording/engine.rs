use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::{ImageFormat, ImageReader};
use serde::Serialize;
use serde_json::json;

use crate::events::EventQueue;
use crate::models::{PublicResource, ResourceId, ResourceMime};
use crate::protocol::{
    RecordingPrepareParams, RecordingSessionParams, RecordingStartParams, ResourceParams,
};
use crate::recording::native::{
    build_pipeline_plan, NativeRecorder, NativeRecordingBackend, NativeRecordingCapabilities,
};
use crate::recording::state::{RecordingPhase, RecordingStateMachine};
use crate::resources::ResourceRegistry;
use crate::ImageError;

const RECORDING_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const PREVIEW_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_DIMENSION: u32 = 32_768;
const MAX_PIXELS: u64 = 100_000_000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedRecordingResponse {
    pub session_id: String,
    pub source_label: String,
    pub source_width: u32,
    pub source_height: u32,
    pub preview: PublicResource,
}

struct ActiveSession {
    session_id: String,
    source_width: u32,
    source_height: u32,
    preview_resource_id: ResourceId,
    output_path: PathBuf,
}

#[derive(Default)]
struct EngineState {
    machine: RecordingStateMachine,
    active: Option<ActiveSession>,
    completed: Option<PublicResource>,
}

pub struct RecordingEngine {
    recorder: NativeRecorder,
    resources: Arc<ResourceRegistry>,
    events: Arc<EventQueue>,
    state: Arc<Mutex<EngineState>>,
}

impl RecordingEngine {
    pub fn new(
        backend: Arc<dyn NativeRecordingBackend>,
        resources: Arc<ResourceRegistry>,
        events: Arc<EventQueue>,
    ) -> Self {
        let state = Arc::new(Mutex::new(EngineState::default()));
        let recorder = NativeRecorder::new(backend);
        let terminal_state = state.clone();
        let terminal_resources = resources.clone();
        let terminal_events = events.clone();
        recorder.set_terminal_handler(Arc::new(move |session_id, error| {
            let Ok(mut state) = terminal_state.lock() else {
                return;
            };
            if state
                .active
                .as_ref()
                .map(|active| active.session_id.as_str())
                != Some(session_id.as_str())
            {
                return;
            }
            let _ = state.machine.cancel(&session_id);
            cleanup_active_resources(&terminal_resources, &mut state);
            let _ = emit_recording_error(&terminal_events, &session_id, &error);
        }));
        Self {
            recorder,
            resources,
            events,
            state,
        }
    }

    pub fn capabilities(&self) -> NativeRecordingCapabilities {
        self.recorder.capabilities()
    }

    pub fn has_active(&self) -> Result<bool, ImageError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| engine_error())?
            .active
            .is_some())
    }

    pub fn prepare(
        &self,
        params: RecordingPrepareParams,
        now_ms: u64,
    ) -> Result<PreparedRecordingResponse, ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        if matches!(
            state.machine.phase(),
            RecordingPhase::Prepared | RecordingPhase::Recording | RecordingPhase::Paused
        ) {
            return Err(ImageError::new(
                "IMAGE_RECORDING_ACTIVE",
                "Another recording is already active",
            ));
        }
        let prepared = self.recorder.prepare(params.source, params.options)?;
        let result = (|| {
            let (preview_width, preview_height) = validate_preview(
                &prepared.preview_png,
                prepared.source_width,
                prepared.source_height,
            )?;
            let preview_path = self
                .resources
                .resource_root()
                .join(format!("{}.png", uuid::Uuid::new_v4()));
            fs::write(&preview_path, &prepared.preview_png).map_err(|_| storage_error())?;
            let preview = match self.resources.register_with_dimensions(
                &preview_path,
                ResourceMime::Png,
                preview_width,
                preview_height,
                now_ms,
                PREVIEW_TTL,
            ) {
                Ok(preview) => preview,
                Err(error) => {
                    let _ = fs::remove_file(preview_path);
                    return Err(error);
                }
            };
            let state_prepared = match state.machine.prepare(
                prepared.source_label.clone(),
                prepared.source_width,
                prepared.source_height,
            ) {
                Ok(prepared) => prepared,
                Err(error) => {
                    let _ = self.resources.release(&preview.resource_id);
                    return Err(error);
                }
            };
            let output_path = self
                .resources
                .resource_root()
                .join(format!("{}.webm", uuid::Uuid::new_v4()));
            state.active = Some(ActiveSession {
                session_id: state_prepared.session_id.clone(),
                source_width: prepared.source_width,
                source_height: prepared.source_height,
                preview_resource_id: preview.resource_id.clone(),
                output_path,
            });
            Ok(PreparedRecordingResponse {
                session_id: state_prepared.session_id,
                source_label: prepared.source_label,
                source_width: prepared.source_width,
                source_height: prepared.source_height,
                preview,
            })
        })();
        if result.is_err() {
            let _ = self.recorder.cancel("");
        }
        result
    }

    pub fn start(&self, params: RecordingStartParams) -> Result<(), ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        let active = active_for(&state, &params.session_id)?;
        let plan = build_pipeline_plan(
            active.source_width,
            active.source_height,
            params.region,
            &params.resolution,
            params.frame_rate,
        )?;
        let output_path = active.output_path.clone();
        state.machine.start(&params.session_id)?;
        if let Err(error) = self.recorder.start(&params.session_id, &plan, &output_path) {
            let _ = state.machine.cancel(&params.session_id);
            self.cleanup_active(&mut state);
            let _ = self.recorder.cancel(&params.session_id);
            self.emit_error(&params.session_id, &error)?;
            return Err(error);
        }
        Ok(())
    }

    pub fn pause(&self, params: RecordingSessionParams) -> Result<(), ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        active_for(&state, &params.session_id)?;
        state.machine.pause(&params.session_id)?;
        if let Err(error) = self.recorder.pause(&params.session_id) {
            self.fail_backend_terminal(&mut state, &params.session_id, &error)?;
            return Err(error);
        }
        Ok(())
    }

    pub fn resume(&self, params: RecordingSessionParams) -> Result<(), ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        active_for(&state, &params.session_id)?;
        state.machine.resume(&params.session_id)?;
        if let Err(error) = self.recorder.resume(&params.session_id) {
            self.fail_backend_terminal(&mut state, &params.session_id, &error)?;
            return Err(error);
        }
        Ok(())
    }

    pub fn stop(
        &self,
        params: RecordingSessionParams,
        now_ms: u64,
    ) -> Result<PublicResource, ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        let active = active_for(&state, &params.session_id)?;
        if !matches!(
            state.machine.phase(),
            RecordingPhase::Recording | RecordingPhase::Paused
        ) {
            return Err(ImageError::new(
                "IMAGE_RECORDING_STATE_INVALID",
                "Recording state transition is invalid",
            ));
        }
        let output_path = active.output_path.clone();
        if let Err(error) = self.recorder.stop(&params.session_id) {
            self.fail_backend_terminal(&mut state, &params.session_id, &error)?;
            return Err(error);
        }
        if let Err(error) = validate_webm(&output_path) {
            self.fail_terminal(&mut state, &params.session_id, &error)?;
            return Err(error);
        }
        let resource =
            match self
                .resources
                .register(&output_path, ResourceMime::Webm, now_ms, RECORDING_TTL)
            {
                Ok(resource) => resource,
                Err(error) => {
                    self.fail_terminal(&mut state, &params.session_id, &error)?;
                    return Err(error);
                }
            };
        if let Err(error) = state
            .machine
            .complete(&params.session_id, resource.resource_id.clone())
        {
            let _ = self.resources.release(&resource.resource_id);
            self.fail_terminal(&mut state, &params.session_id, &error)?;
            return Err(error);
        }
        if let Some(active) = state.active.take() {
            let _ = self.resources.release(&active.preview_resource_id);
        }
        state.completed = Some(resource.clone());
        self.emit_completed(&resource)?;
        Ok(resource)
    }

    pub fn cancel(&self, params: RecordingSessionParams) -> Result<(), ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        if state.machine.cancel(&params.session_id)? {
            let backend_result = self.recorder.cancel(&params.session_id);
            self.cleanup_active(&mut state);
            backend_result?;
        }
        Ok(())
    }

    pub fn complete_external(&self, resource: PublicResource) -> Result<(), ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        state.completed = Some(resource.clone());
        self.emit_completed(&resource)
    }

    pub fn discard(&self, params: ResourceParams, now_ms: u64) -> Result<(), ImageError> {
        self.validate_resource(&params.resource_id, now_ms)?;
        self.resources.release(&params.resource_id)?;
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        if state
            .completed
            .as_ref()
            .map(|resource| &resource.resource_id)
            == Some(&params.resource_id)
        {
            state.completed = None;
        }
        Ok(())
    }

    pub fn validate_resource(
        &self,
        resource_id: &ResourceId,
        now_ms: u64,
    ) -> Result<(), ImageError> {
        let descriptor = self.resources.resolve_current(resource_id, now_ms)?;
        if matches!(descriptor.mime, ResourceMime::Webm | ResourceMime::Mp4) {
            Ok(())
        } else {
            Err(ImageError::new(
                "IMAGE_RECORDING_RESOURCE_INVALID",
                "Recording resource is invalid",
            ))
        }
    }

    pub fn replay_completed(&self) -> Result<(), ImageError> {
        let completed = self
            .state
            .lock()
            .map_err(|_| engine_error())?
            .completed
            .clone();
        if let Some(resource) = completed {
            self.emit_completed(&resource)?;
        }
        Ok(())
    }

    pub fn interrupt_external(&self, session_id: &str) -> Result<(), ImageError> {
        self.emit_error(
            session_id,
            &ImageError::new("IMAGE_RECORDING_INTERRUPTED", "Recording was interrupted"),
        )
    }

    pub fn shutdown(&self) -> Result<(), ImageError> {
        let mut state = self.state.lock().map_err(|_| engine_error())?;
        if let Some(session_id) = state.machine.shutdown_cleanup() {
            let backend_result = self.recorder.cancel(&session_id);
            self.cleanup_active(&mut state);
            backend_result?;
        }
        Ok(())
    }

    fn cleanup_active(&self, state: &mut EngineState) {
        cleanup_active_resources(&self.resources, state);
    }

    fn fail_terminal(
        &self,
        state: &mut EngineState,
        session_id: &str,
        error: &ImageError,
    ) -> Result<(), ImageError> {
        let _ = state.machine.cancel(session_id);
        self.cleanup_active(state);
        self.emit_error(session_id, error)
    }

    fn fail_backend_terminal(
        &self,
        state: &mut EngineState,
        session_id: &str,
        error: &ImageError,
    ) -> Result<(), ImageError> {
        let _ = state.machine.cancel(session_id);
        let _ = self.recorder.cancel(session_id);
        self.cleanup_active(state);
        self.emit_error(session_id, error)
    }

    fn emit_completed(&self, resource: &PublicResource) -> Result<(), ImageError> {
        self.events.emit(json!({
            "type": "image.recording.completed",
            "resourceId": resource.resource_id,
            "mime": resource.mime,
            "byteLength": resource.byte_length,
            "width": resource.width,
            "height": resource.height
        }))
    }

    fn emit_error(&self, session_id: &str, error: &ImageError) -> Result<(), ImageError> {
        emit_recording_error(&self.events, session_id, error)
    }
}

impl Drop for RecordingEngine {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn cleanup_active_resources(resources: &ResourceRegistry, state: &mut EngineState) {
    if let Some(active) = state.active.take() {
        let _ = resources.release(&active.preview_resource_id);
        let _ = fs::remove_file(active.output_path);
    }
}

fn emit_recording_error(
    events: &EventQueue,
    session_id: &str,
    error: &ImageError,
) -> Result<(), ImageError> {
    events.emit(json!({
        "type": "image.recording.error",
        "sessionId": session_id,
        "code": error.code,
        "message": error.message
    }))
}

fn active_for<'a>(
    state: &'a EngineState,
    session_id: &str,
) -> Result<&'a ActiveSession, ImageError> {
    match state.active.as_ref() {
        Some(active) if active.session_id == session_id => Ok(active),
        Some(_) => Err(ImageError::new(
            "IMAGE_RECORDING_SESSION_INVALID",
            "Recording session is invalid",
        )),
        None => Err(ImageError::new(
            "IMAGE_RECORDING_STATE_INVALID",
            "Recording state transition is invalid",
        )),
    }
}

fn validate_webm(path: &Path) -> Result<(), ImageError> {
    let mut file = fs::File::open(path).map_err(|_| storage_error())?;
    let mut signature = [0_u8; 4];
    file.read_exact(&mut signature)
        .map_err(|_| backend_error())?;
    if signature == [0x1a, 0x45, 0xdf, 0xa3] {
        Ok(())
    } else {
        Err(backend_error())
    }
}

fn validate_preview(
    bytes: &[u8],
    source_width: u32,
    source_height: u32,
) -> Result<(u32, u32), ImageError> {
    validate_dimensions(source_width, source_height)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(backend_error());
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| backend_error())?;
    if reader.format() != Some(ImageFormat::Png) {
        return Err(backend_error());
    }
    let (width, height) = reader.into_dimensions().map_err(|_| backend_error())?;
    validate_dimensions(width, height)?;
    image::load_from_memory_with_format(bytes, ImageFormat::Png).map_err(|_| backend_error())?;
    Ok((width, height))
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), ImageError> {
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        Err(backend_error())
    } else {
        Ok(())
    }
}

fn backend_error() -> ImageError {
    ImageError::new("IMAGE_RECORDING_BACKEND_FAILED", "Recording backend failed")
}

fn storage_error() -> ImageError {
    ImageError::new("IMAGE_RECORDING_IO_FAILED", "Recording storage failed")
}

fn engine_error() -> ImageError {
    ImageError::new("IMAGE_RECORDING_FAILED", "Recording service failed")
}
