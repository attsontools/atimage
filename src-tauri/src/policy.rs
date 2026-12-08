use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use atimage::ServiceSupervisorError;
use serde::Deserialize;
use serde_json::Value;

type Result<T> = std::result::Result<T, ServiceSupervisorError>;

pub fn policy_error() -> ServiceSupervisorError {
    ServiceSupervisorError::new(
        "IMAGE_SHELL_REQUEST_INVALID",
        "Image shell request is invalid",
    )
}

pub fn resource_origin(origin: &str) -> Option<&str> {
    matches!(
        origin,
        "tauri://localhost"
            | "http://tauri.localhost"
            | "http://127.0.0.1:1432"
            | "http://localhost:1432"
    )
    .then_some(origin)
}

pub struct Auxiliary {
    pub entry: &'static str,
    pub overlay: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    Hide,
    Destroy,
}

pub fn close_action(label: &str, retain: bool) -> CloseAction {
    if label == "capture-overlay" && retain {
        CloseAction::Hide
    } else {
        CloseAction::Destroy
    }
}

pub fn auxiliary(id: &str, payload: &Value) -> Result<Auxiliary> {
    let object = payload.as_object().ok_or_else(policy_error)?;
    match id {
        "capture-overlay" | "recording-overlay" => {
            let plain = object.is_empty()
                || (object.len() == 1
                    && matches!(
                        object.get("source").and_then(Value::as_str),
                        Some("main" | "globalShortcut")
                    ));
            let main_recording = id == "recording-overlay"
                && object.len() == 2
                && object.get("source") == Some(&serde_json::json!("main"))
                && object.get("recordingOptions").is_some_and(|options| {
                    serde_json::from_value::<atimage::protocol::RecordingOptions>(options.clone())
                        .is_ok_and(|options| {
                            matches!(options.resolution.as_str(), "original" | "1080" | "720")
                                && (1..=120).contains(&options.frame_rate)
                        })
                });
            if !plain && !main_recording {
                return Err(policy_error());
            }
            Ok(Auxiliary {
                entry: if id == "capture-overlay" {
                    "capture.html"
                } else {
                    "recording.html"
                },
                overlay: true,
            })
        }
        "pin" => {
            let id = object
                .get("resourceId")
                .and_then(Value::as_str)
                .ok_or_else(policy_error)?;
            if object.len() != 1
                || id.is_empty()
                || id.len() > 256
                || id.chars().any(char::is_control)
            {
                return Err(policy_error());
            }
            Ok(Auxiliary {
                entry: "pin.html",
                overlay: false,
            })
        }
        _ => Err(policy_error()),
    }
}

pub fn validate_control(label: &str, control: &str) -> Result<()> {
    let overlay = matches!(label, "capture-overlay" | "recording-overlay");
    let pin = label.starts_with("pin-") && label.len() <= 64;
    if (overlay || pin) && matches!(control, "close" | "drag" | "resize")
        || overlay && control == "input-region"
    {
        Ok(())
    } else {
        Err(policy_error())
    }
}

pub fn validate_size(width: f64, height: f64) -> Result<()> {
    if width.is_finite()
        && height.is_finite()
        && (1.0..=4096.0).contains(&width)
        && (1.0..=4096.0).contains(&height)
    {
        Ok(())
    } else {
        Err(policy_error())
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShortcutEntry {
    pub id: String,
    pub accelerator: String,
    pub window_id: String,
    pub payload: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShortcutSync {
    #[serde(rename = "type")]
    kind: String,
    entries: Vec<ShortcutEntry>,
}

pub fn shortcut_entries(event: &Value) -> Result<Vec<ShortcutEntry>> {
    let sync: ShortcutSync = serde_json::from_value(event.clone()).map_err(|_| policy_error())?;
    if sync.kind != "host.shortcuts.sync" || sync.entries.len() > 2 {
        return Err(policy_error());
    }
    for (index, entry) in sync.entries.iter().enumerate() {
        if !matches!(
            (entry.id.as_str(), entry.window_id.as_str()),
            ("capture", "capture-overlay") | ("recording", "recording-overlay")
        ) || entry.accelerator.is_empty()
            || entry.accelerator.len() > 128
            || entry
                .accelerator
                .parse::<tauri_plugin_global_shortcut::Shortcut>()
                .is_err()
            || entry.payload != serde_json::json!({"source":"globalShortcut"})
            || sync.entries[..index].iter().any(|previous| {
                previous.id == entry.id || previous.accelerator == entry.accelerator
            })
        {
            return Err(policy_error());
        }
    }
    Ok(sync.entries)
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PrivateResource {
    resource_id: String,
    path: PathBuf,
    mime: String,
    byte_length: u64,
    generation: String,
    expires_at_ms: u64,
}

struct Entry {
    window: String,
    descriptor: PrivateResource,
}
#[derive(Default)]
struct ResourceState {
    generation: Option<String>,
    entries: HashMap<String, Entry>,
}

pub struct ResourceSessions {
    root: PathBuf,
    state: Mutex<ResourceState>,
    clock: std::sync::Arc<dyn Fn() -> u64 + Send + Sync>,
}

pub struct ResourceBody {
    pub bytes: Vec<u8>,
    pub status: u16,
    pub mime: String,
    pub content_range: Option<String>,
    pub length: u64,
}

impl ResourceSessions {
    pub fn new(root: PathBuf) -> Self {
        Self::with_clock(root, std::sync::Arc::new(now_ms))
    }

    pub fn with_clock(root: PathBuf, clock: std::sync::Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        Self {
            root,
            state: Mutex::new(ResourceState::default()),
            clock,
        }
    }

    pub fn register(&self, window: &str, descriptor: &Value) -> Result<String> {
        let mut descriptor: PrivateResource =
            serde_json::from_value(descriptor.clone()).map_err(|_| policy_error())?;
        if window != "main" && validate_control(window, "close").is_err() {
            return Err(policy_error());
        }
        if descriptor.resource_id.is_empty()
            || descriptor.generation.is_empty()
            || descriptor.expires_at_ms < (self.clock)()
            || !matches!(
                descriptor.mime.as_str(),
                "image/png" | "image/jpeg" | "image/webp" | "video/webm" | "video/mp4"
            )
            || descriptor.byte_length > 4 * 1024 * 1024 * 1024
        {
            return Err(policy_error());
        }
        let root = self.root.canonicalize().map_err(|_| policy_error())?;
        descriptor.path = descriptor.path.canonicalize().map_err(|_| policy_error())?;
        let metadata = descriptor.path.metadata().map_err(|_| policy_error())?;
        if !descriptor.path.starts_with(root)
            || !metadata.is_file()
            || metadata.len() != descriptor.byte_length
        {
            return Err(policy_error());
        }
        let mut state = self.state.lock().map_err(|_| policy_error())?;
        if state.generation.as_ref() != Some(&descriptor.generation) {
            state.entries.clear();
            state.generation = Some(descriptor.generation.clone());
        }
        let now = (self.clock)();
        state
            .entries
            .retain(|_, entry| entry.descriptor.expires_at_ms >= now);
        if let Some((token, _)) = state
            .entries
            .iter()
            .find(|(_, entry)| entry.window == window && entry.descriptor == descriptor)
        {
            return Ok(resource_url(token));
        }
        if state.entries.len() >= 1024 {
            return Err(policy_error());
        }
        let token = uuid::Uuid::new_v4().to_string();
        state.entries.insert(
            token.clone(),
            Entry {
                window: window.into(),
                descriptor,
            },
        );
        Ok(resource_url(&token))
    }

    pub fn read(&self, window: &str, token: &str, range: Option<&str>) -> Result<ResourceBody> {
        self.read_method(window, token, range, false)
    }

    pub fn read_method(
        &self,
        window: &str,
        token: &str,
        range: Option<&str>,
        head: bool,
    ) -> Result<ResourceBody> {
        let mut state = self.state.lock().map_err(|_| policy_error())?;
        let now = (self.clock)();
        state
            .entries
            .retain(|_, entry| entry.descriptor.expires_at_ms >= now);
        let entry = state.entries.get(token).ok_or_else(policy_error)?;
        if entry.window != window || entry.descriptor.expires_at_ms < (self.clock)() {
            return Err(policy_error());
        }
        let descriptor = entry.descriptor.clone();
        drop(state);
        let root = self.root.canonicalize().map_err(|_| policy_error())?;
        let path = descriptor.path.canonicalize().map_err(|_| policy_error())?;
        if path != descriptor.path || !path.starts_with(root) {
            return Err(policy_error());
        }
        let mut file = std::fs::File::open(&path).map_err(|_| policy_error())?;
        let metadata = file.metadata().map_err(|_| policy_error())?;
        if !metadata.is_file() || metadata.len() != descriptor.byte_length {
            return Err(policy_error());
        }
        let size = descriptor.byte_length;
        let requested = range
            .map(|header| {
                atimage::recording::preview::parse_byte_range(header, size)
                    .map_err(|_| policy_error())
            })
            .transpose()?;
        let (start, length, status, content_range) = if let Some(requested) = requested {
            let end = requested
                .end
                .min(requested.start.saturating_add(2 * 1024 * 1024 - 1));
            (
                requested.start,
                end - requested.start + 1,
                206,
                Some(format!("bytes {}-{end}/{size}", requested.start)),
            )
        } else if !head && descriptor.mime.starts_with("video/") && size > 2 * 1024 * 1024 {
            let length = 2 * 1024 * 1024;
            (
                0,
                length,
                206,
                Some(format!("bytes 0-{}/{size}", length - 1)),
            )
        } else {
            if size > 512 * 1024 * 1024 && !head {
                return Err(policy_error());
            }
            (0, size, 200, None)
        };
        let bytes = if head {
            Vec::new()
        } else {
            file.seek(SeekFrom::Start(start))
                .map_err(|_| policy_error())?;
            let mut bytes = vec![0; length as usize];
            file.read_exact(&mut bytes).map_err(|_| policy_error())?;
            bytes
        };
        Ok(ResourceBody {
            bytes,
            status,
            mime: descriptor.mime,
            content_range,
            length,
        })
    }

    pub fn revoke_window(&self, window: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.entries.retain(|_, entry| entry.window != window);
        }
    }
    pub fn revoke_resource(&self, id: &str) {
        if let Ok(mut state) = self.state.lock() {
            state
                .entries
                .retain(|_, entry| entry.descriptor.resource_id != id);
        }
    }
    pub fn revoke_all(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.entries.clear();
            state.generation = None;
        }
    }
}

fn resource_url(token: &str) -> String {
    if cfg!(windows) {
        format!("http://image-resource.localhost/{token}")
    } else {
        format!("image-resource://localhost/{token}")
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn input_region_hits(region: Option<&InputRegion>, x: f64, y: f64) -> bool {
    region.is_none_or(|region| {
        x >= region.x
            && y >= region.y
            && x <= region.x + region.width
            && y <= region.y + region.height
    })
}
