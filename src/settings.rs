use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ImageError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageSettings {
    pub capture_shortcut: String,
    pub recording_shortcut: String,
}

impl Default for ImageSettings {
    fn default() -> Self {
        Self {
            capture_shortcut: "CommandOrControl+Shift+A".into(),
            recording_shortcut: "CommandOrControl+Shift+R".into(),
        }
    }
}

pub struct SettingsStore {
    path: PathBuf,
    settings: ImageSettings,
}

impl SettingsStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, ImageError> {
        let root = root.as_ref();
        fs::create_dir_all(root).map_err(|_| settings_error())?;
        let path = root.join("settings.json");
        let settings = if path.is_file() {
            let bytes = fs::read(&path).map_err(|_| settings_error())?;
            let parsed: ImageSettings =
                serde_json::from_slice(&bytes).map_err(|_| settings_error())?;
            validate_shortcut(&parsed.capture_shortcut)?;
            validate_shortcut(&parsed.recording_shortcut)?;
            parsed
        } else {
            ImageSettings::default()
        };
        Ok(Self { path, settings })
    }

    pub fn get(&self) -> ImageSettings {
        self.settings.clone()
    }

    pub fn set_capture_shortcut(&mut self, shortcut: &str) -> Result<(), ImageError> {
        validate_shortcut(shortcut)?;
        let mut next = self.settings.clone();
        next.capture_shortcut = shortcut.to_string();
        self.persist(&next)?;
        self.settings = next;
        Ok(())
    }

    pub fn set_recording_shortcut(&mut self, shortcut: &str) -> Result<(), ImageError> {
        validate_shortcut(shortcut)?;
        let mut next = self.settings.clone();
        next.recording_shortcut = shortcut.to_string();
        self.persist(&next)?;
        self.settings = next;
        Ok(())
    }

    fn persist(&self, settings: &ImageSettings) -> Result<(), ImageError> {
        let bytes = serde_json::to_vec_pretty(settings).map_err(|_| settings_error())?;
        let temporary = self.path.with_extension("json.tmp");
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&temporary)
            .map_err(|_| settings_error())?;
        file.write_all(&bytes).map_err(|_| settings_error())?;
        file.sync_all().map_err(|_| settings_error())?;
        atomic_replace(&temporary, &self.path).map_err(|_| settings_error())?;
        Ok(())
    }
}

#[cfg(not(windows))]
fn atomic_replace(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::rename(source, destination)
}

#[cfg(windows)]
fn atomic_replace(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::iter::once;
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, replacement: *const u16, flags: u32) -> i32;
    }

    let source = source
        .as_os_str()
        .encode_wide()
        .chain(once(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(once(0))
        .collect::<Vec<_>>();
    let result = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn validate_shortcut(shortcut: &str) -> Result<(), ImageError> {
    if shortcut.chars().count() > 128 || shortcut.chars().any(char::is_control) {
        return Err(shortcut_error());
    }
    let parts = shortcut.split('+').collect::<Vec<_>>();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
        return Err(shortcut_error());
    }
    let has_modifier = parts[..parts.len() - 1].iter().any(|part| {
        matches!(
            *part,
            "CommandOrControl" | "Command" | "Control" | "Shift" | "Alt" | "Super"
        )
    });
    if !has_modifier || parts.last().is_some_and(|key| key.len() > 32) {
        return Err(shortcut_error());
    }
    Ok(())
}

fn shortcut_error() -> ImageError {
    ImageError::new("IMAGE_SHORTCUT_INVALID", "Shortcut is invalid")
}

fn settings_error() -> ImageError {
    ImageError::new("IMAGE_SETTINGS_FAILED", "Unable to access image settings")
}
