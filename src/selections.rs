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
    fn consume_file(&self, token: &str) -> Result<SelectedFile, ImageError>;
    fn consume_directory(&self, token: &str) -> Result<SelectedDirectory, ImageError>;
    fn consume_save_target(&self, token: &str) -> Result<SelectedSaveTarget, ImageError>;
}

pub struct UnavailableSelections;

impl SelectionResolver for UnavailableSelections {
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
