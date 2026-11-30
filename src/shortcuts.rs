use serde_json::{json, Value};

use crate::settings::ImageSettings;
use crate::ImageError;

#[derive(Debug, Clone, Default)]
pub struct ShortcutEnvironment {
    unavailable_reason: Option<&'static str>,
}

impl ShortcutEnvironment {
    pub fn wayland() -> Self {
        Self {
            unavailable_reason: Some("Global shortcuts are unavailable in this Wayland session"),
        }
    }

    pub fn unavailable_reason(&self) -> Option<&'static str> {
        self.unavailable_reason
    }
}

pub fn sync_event(settings: &ImageSettings) -> Value {
    json!({
        "type": "host.shortcuts.sync",
        "entries": [
            {
                "id": "capture",
                "accelerator": settings.capture_shortcut,
                "windowId": "capture-overlay",
                "payload": { "source": "globalShortcut" }
            },
            {
                "id": "recording",
                "accelerator": settings.recording_shortcut,
                "windowId": "recording-overlay",
                "payload": { "source": "globalShortcut" }
            }
        ]
    })
}

pub fn response(
    shortcut: String,
    default_shortcut: &str,
    environment: &ShortcutEnvironment,
) -> Value {
    json!({
        "shortcut": shortcut,
        "defaultShortcut": default_shortcut,
        "unavailableReason": environment.unavailable_reason(),
        "systemShortcutCommand": Value::Null,
        "registrationError": Value::Null
    })
}

pub fn validate_pair(settings: &ImageSettings) -> Result<(), ImageError> {
    if settings.capture_shortcut == settings.recording_shortcut {
        Err(ImageError::new(
            "IMAGE_SHORTCUT_CONFLICT",
            "Image shortcuts must be unique",
        ))
    } else {
        Ok(())
    }
}
