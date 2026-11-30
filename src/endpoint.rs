use std::{fs, path::Path};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::transport::ServiceError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
    pub service_version: String,
}

pub fn write_endpoint(path: &Path, endpoint: &Endpoint) -> Result<(), ServiceError> {
    validate(endpoint)?;
    let parent = path.parent().ok_or_else(endpoint_error)?;
    fs::create_dir_all(parent).map_err(|_| endpoint_error())?;
    let temporary = path.with_extension(format!("tmp-{}", Uuid::new_v4()));
    let bytes = serde_json::to_vec(endpoint).map_err(|_| endpoint_error())?;
    fs::write(&temporary, bytes).map_err(|_| endpoint_error())?;
    set_private_permissions(&temporary)?;
    fs::rename(&temporary, path).map_err(|_| endpoint_error())
}

pub fn read_endpoint(path: &Path) -> Result<Endpoint, ServiceError> {
    let bytes = fs::read(path).map_err(|_| {
        ServiceError::new(
            "IMAGE_SERVICE_ENDPOINT_READ_FAILED",
            "Cannot read service endpoint",
        )
    })?;
    let endpoint = serde_json::from_slice(&bytes).map_err(|_| endpoint_error())?;
    validate(&endpoint)?;
    Ok(endpoint)
}

fn validate(endpoint: &Endpoint) -> Result<(), ServiceError> {
    if endpoint.port == 0
        || endpoint.token.trim().is_empty()
        || endpoint.service_version.trim().is_empty()
    {
        return Err(endpoint_error());
    }
    Ok(())
}

fn endpoint_error() -> ServiceError {
    ServiceError::new(
        "IMAGE_SERVICE_ENDPOINT_INVALID",
        "Service endpoint is invalid",
    )
}

fn set_private_permissions(path: &Path) -> Result<(), ServiceError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)
            .map_err(|_| endpoint_error())?
            .permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(path, permissions).map_err(|_| endpoint_error())?;
    }
    Ok(())
}
