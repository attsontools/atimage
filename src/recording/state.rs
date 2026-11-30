use serde::Serialize;

use crate::models::ResourceId;
use crate::ImageError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordingPhase {
    Idle,
    Prepared,
    Recording,
    Paused,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedRecording {
    pub session_id: String,
    pub source_label: String,
    pub source_width: u32,
    pub source_height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedRecording {
    pub session_id: String,
    pub resource_id: ResourceId,
}

struct ActiveRecording {
    prepared: PreparedRecording,
    phase: RecordingPhase,
}

#[derive(Default)]
pub struct RecordingStateMachine {
    active: Option<ActiveRecording>,
    completed: Option<CompletedRecording>,
    last_cancelled: Option<String>,
}

impl RecordingStateMachine {
    pub fn phase(&self) -> RecordingPhase {
        self.active
            .as_ref()
            .map(|active| active.phase)
            .or_else(|| self.completed.as_ref().map(|_| RecordingPhase::Completed))
            .unwrap_or(RecordingPhase::Idle)
    }

    pub fn prepare(
        &mut self,
        source_label: impl Into<String>,
        source_width: u32,
        source_height: u32,
    ) -> Result<PreparedRecording, ImageError> {
        if self.active.is_some() {
            return Err(ImageError::new(
                "IMAGE_RECORDING_ACTIVE",
                "Another recording is already active",
            ));
        }
        let prepared = PreparedRecording {
            session_id: uuid::Uuid::new_v4().to_string(),
            source_label: source_label.into(),
            source_width,
            source_height,
        };
        self.active = Some(ActiveRecording {
            prepared: prepared.clone(),
            phase: RecordingPhase::Prepared,
        });
        self.completed = None;
        self.last_cancelled = None;
        Ok(prepared)
    }

    pub fn start(&mut self, session_id: &str) -> Result<(), ImageError> {
        self.transition(
            session_id,
            RecordingPhase::Prepared,
            RecordingPhase::Recording,
        )
    }

    pub fn pause(&mut self, session_id: &str) -> Result<(), ImageError> {
        self.transition(
            session_id,
            RecordingPhase::Recording,
            RecordingPhase::Paused,
        )
    }

    pub fn resume(&mut self, session_id: &str) -> Result<(), ImageError> {
        self.transition(
            session_id,
            RecordingPhase::Paused,
            RecordingPhase::Recording,
        )
    }

    pub fn complete(
        &mut self,
        session_id: &str,
        resource_id: ResourceId,
    ) -> Result<CompletedRecording, ImageError> {
        let active = self.active.as_ref().ok_or_else(state_error)?;
        if active.prepared.session_id != session_id {
            return Err(session_error());
        }
        if !matches!(
            active.phase,
            RecordingPhase::Recording | RecordingPhase::Paused
        ) {
            return Err(state_error());
        }
        let completed = CompletedRecording {
            session_id: session_id.to_string(),
            resource_id,
        };
        self.active = None;
        self.completed = Some(completed.clone());
        Ok(completed)
    }

    pub fn completed(&self) -> Option<&CompletedRecording> {
        self.completed.as_ref()
    }

    pub fn cancel(&mut self, session_id: &str) -> Result<bool, ImageError> {
        if self.last_cancelled.as_deref() == Some(session_id) && self.active.is_none() {
            return Ok(false);
        }
        let active = self.active.as_ref().ok_or_else(session_error)?;
        if active.prepared.session_id != session_id {
            return Err(session_error());
        }
        self.active = None;
        self.last_cancelled = Some(session_id.to_string());
        Ok(true)
    }

    pub fn shutdown_cleanup(&mut self) -> Option<String> {
        self.active.take().map(|active| active.prepared.session_id)
    }

    fn transition(
        &mut self,
        session_id: &str,
        expected: RecordingPhase,
        next: RecordingPhase,
    ) -> Result<(), ImageError> {
        let active = self.active.as_mut().ok_or_else(state_error)?;
        if active.prepared.session_id != session_id {
            return Err(session_error());
        }
        if active.phase != expected {
            return Err(state_error());
        }
        active.phase = next;
        Ok(())
    }
}

fn state_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_STATE_INVALID",
        "Recording state transition is invalid",
    )
}

fn session_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_SESSION_INVALID",
        "Recording session is invalid",
    )
}
