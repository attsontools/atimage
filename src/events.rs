use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;

use crate::ImageError;

pub struct EventQueue {
    events: Mutex<Vec<Value>>,
    broadcast: tokio::sync::broadcast::Sender<Value>,
}

impl EventQueue {
    pub fn emit<T: Serialize>(&self, event: T) -> Result<(), ImageError> {
        let event = serde_json::to_value(event).map_err(|_| event_error())?;
        let mut events = self.events.lock().map_err(|_| event_error())?;
        if events.len() == 256 {
            events.remove(0);
        }
        events.push(event.clone());
        drop(events);
        let _ = self.broadcast.send(event);
        Ok(())
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Value> {
        self.broadcast.subscribe()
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

impl Default for EventQueue {
    fn default() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            broadcast: tokio::sync::broadcast::channel(256).0,
        }
    }
}
