use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use atimage::selections::{SelectedDirectory, SelectedFile, SelectedSaveTarget, SelectionResolver};
use atimage::ImageError;

#[derive(Default)]
pub struct FakeSelections {
    files: Mutex<HashMap<String, SelectedFile>>,
    directories: Mutex<HashMap<String, SelectedDirectory>>,
    save_targets: Mutex<HashMap<String, SelectedSaveTarget>>,
}

#[allow(dead_code)]
impl FakeSelections {
    pub fn add_file(&self, token: &str, path: PathBuf, name: &str) {
        self.files.lock().unwrap().insert(
            token.into(),
            SelectedFile {
                path,
                name: name.into(),
            },
        );
    }

    pub fn add_directory(&self, token: &str, path: PathBuf, name: &str) {
        self.directories.lock().unwrap().insert(
            token.into(),
            SelectedDirectory {
                path,
                name: name.into(),
            },
        );
    }

    pub fn add_save_target(&self, token: &str, path: PathBuf, name: &str) {
        self.save_targets.lock().unwrap().insert(
            token.into(),
            SelectedSaveTarget {
                path,
                name: name.into(),
            },
        );
    }
}

impl SelectionResolver for FakeSelections {
    fn consume_file(&self, token: &str) -> Result<SelectedFile, ImageError> {
        self.files
            .lock()
            .unwrap()
            .remove(token)
            .ok_or_else(selection_error)
    }

    fn consume_directory(&self, token: &str) -> Result<SelectedDirectory, ImageError> {
        self.directories
            .lock()
            .unwrap()
            .remove(token)
            .ok_or_else(selection_error)
    }

    fn consume_save_target(&self, token: &str) -> Result<SelectedSaveTarget, ImageError> {
        self.save_targets
            .lock()
            .unwrap()
            .remove(token)
            .ok_or_else(selection_error)
    }
}

fn selection_error() -> ImageError {
    ImageError::new(
        "IMAGE_SELECTION_INVALID",
        "Image selection is invalid or consumed",
    )
}
