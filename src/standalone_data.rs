use std::path::PathBuf;

use crate::transport::ServiceError;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DataDirectoryEnvironment {
    pub home: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    pub xdg_data: Option<PathBuf>,
}

pub fn resolve_standalone_data_directory(
    platform: &str,
    environment: &DataDirectoryEnvironment,
) -> Result<PathBuf, ServiceError> {
    let root = match platform {
        "macos" => environment
            .home
            .as_ref()
            .map(|home| home.join("Library").join("Application Support")),
        "windows" => environment.app_data.clone(),
        "linux" => environment.xdg_data.clone().or_else(|| {
            environment
                .home
                .as_ref()
                .map(|home| home.join(".local").join("share"))
        }),
        _ => None,
    }
    .ok_or_else(|| {
        ServiceError::new(
            "IMAGE_DATA_DIRECTORY_UNAVAILABLE",
            "Cannot resolve the Image service data directory",
        )
    })?;
    Ok(root
        .join("com.attson.attool")
        .join("native-services")
        .join("com.attson.image"))
}
