use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;

use crate::ImageError;

#[derive(Default)]
pub struct EventQueue {
    events: Mutex<Vec<Value>>,
}

impl EventQueue {
    pub fn emit<T: Serialize>(&self, event: T) -> Result<(), ImageError> {
        let event = serde_json::to_value(event).map_err(|_| event_error())?;
        self.events.lock().map_err(|_| event_error())?.push(event);
        Ok(())
    }

    pub fn take(&self) -> Result<Vec<Value>, ImageError> {
        let mut events = self.events.lock().map_err(|_| event_error())?;
        Ok(std::mem::take(&mut *events))
    }
}

fn event_error() -> ImageError {
    ImageError::new(
        "IMAGE_EVENT_FAILED",
        "Unable to publish image service event",
    )
}
