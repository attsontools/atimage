use std::ffi::OsString;
use std::path::PathBuf;

use crate::transport::ServiceError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRunOptions {
    pub endpoint_path: PathBuf,
    pub data_directory: PathBuf,
}

pub fn parse_service_args(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<ServiceRunOptions, ServiceError> {
    let mut arguments = arguments.into_iter();
    let mut endpoint_path = None;
    let mut data_directory = None;
    while let Some(argument) = arguments.next() {
        let destination = match argument.to_str() {
            Some("--endpoint") if endpoint_path.is_none() => &mut endpoint_path,
            Some("--data-directory") if data_directory.is_none() => &mut data_directory,
            _ => return Err(invalid_arguments()),
        };
        let path = arguments
            .next()
            .map(PathBuf::from)
            .ok_or_else(invalid_arguments)?;
        if path.as_os_str().is_empty() {
            return Err(invalid_arguments());
        }
        *destination = Some(path);
    }
    match (endpoint_path, data_directory) {
        (Some(endpoint_path), Some(data_directory)) => Ok(ServiceRunOptions {
            endpoint_path,
            data_directory,
        }),
        _ => Err(invalid_arguments()),
    }
}

fn invalid_arguments() -> ServiceError {
    ServiceError::new(
        "IMAGE_SERVICE_ARGUMENT_INVALID",
        "usage: atimage-service --endpoint <path> --data-directory <path>",
    )
}
