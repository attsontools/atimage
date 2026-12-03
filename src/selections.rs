use std::path::PathBuf;

use crate::ImageError;

#[derive(Debug, Clone)]
pub struct SelectedFile {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SelectedDirectory {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SelectedSaveTarget {
    pub path: PathBuf,
    pub name: String,
}

pub trait SelectionResolver: Send + Sync {
    fn has_pending(&self) -> Result<bool, ImageError> {
        Ok(true)
    }
    fn grant(&self, _kind: &str, _path: PathBuf) -> Result<String, ImageError> {
        Err(selection_error())
    }
    fn consume_file(&self, token: &str) -> Result<SelectedFile, ImageError>;
    fn consume_directory(&self, token: &str) -> Result<SelectedDirectory, ImageError>;
    fn consume_save_target(&self, token: &str) -> Result<SelectedSaveTarget, ImageError>;
}

pub struct UnavailableSelections;

impl SelectionResolver for UnavailableSelections {
    fn has_pending(&self) -> Result<bool, ImageError> {
        Ok(false)
    }
    fn consume_file(&self, _token: &str) -> Result<SelectedFile, ImageError> {
        Err(selection_error())
    }

    fn consume_directory(&self, _token: &str) -> Result<SelectedDirectory, ImageError> {
        Err(selection_error())
    }

    fn consume_save_target(&self, _token: &str) -> Result<SelectedSaveTarget, ImageError> {
        Err(selection_error())
    }
}

fn selection_error() -> ImageError {
    ImageError::new(
        "IMAGE_SELECTION_INVALID",
        "Image selection is invalid or consumed",
    )
}

#[derive(Default)]
pub struct DialogSelections {
    entries: std::sync::Mutex<std::collections::HashMap<String, (String, PathBuf)>>,
}

impl DialogSelections {
    fn consume(&self, kind: &str, token: &str) -> Result<PathBuf, ImageError> {
        let mut entries = self.entries.lock().map_err(|_| selection_error())?;
        if entries
            .get(token)
            .is_none_or(|(entry_kind, _)| entry_kind != kind)
        {
            return Err(selection_error());
        }
        Ok(entries.remove(token).ok_or_else(selection_error)?.1)
    }
}

impl SelectionResolver for DialogSelections {
    fn has_pending(&self) -> Result<bool, ImageError> {
        Ok(!self
            .entries
            .lock()
            .map_err(|_| selection_error())?
            .is_empty())
    }
    fn grant(&self, kind: &str, path: PathBuf) -> Result<String, ImageError> {
        if !path.is_absolute() || !matches!(kind, "file" | "directory" | "save") {
            return Err(selection_error());
        }
        let path = if kind == "save" {
            let parent = path
                .parent()
                .ok_or_else(selection_error)?
                .canonicalize()
                .map_err(|_| selection_error())?;
            parent.join(path.file_name().ok_or_else(selection_error)?)
        } else {
            let path = path.canonicalize().map_err(|_| selection_error())?;
            if (kind == "file" && !path.is_file()) || (kind == "directory" && !path.is_dir()) {
                return Err(selection_error());
            }
            path
        };
        let mut entries = self.entries.lock().map_err(|_| selection_error())?;
        if entries.len() >= 1024 {
            return Err(selection_error());
        }
        let token = uuid::Uuid::new_v4().to_string();
        entries.insert(token.clone(), (kind.into(), path));
        Ok(token)
    }
    fn consume_file(&self, token: &str) -> Result<SelectedFile, ImageError> {
        let path = self.consume("file", token)?;
        Ok(SelectedFile {
            name: display_name(&path),
            path,
        })
    }
    fn consume_directory(&self, token: &str) -> Result<SelectedDirectory, ImageError> {
        let path = self.consume("directory", token)?;
        Ok(SelectedDirectory {
            name: display_name(&path),
            path,
        })
    }
    fn consume_save_target(&self, token: &str) -> Result<SelectedSaveTarget, ImageError> {
        let path = self.consume("save", token)?;
        Ok(SelectedSaveTarget {
            name: display_name(&path),
            path,
        })
    }
}
fn display_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
