use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_ENVELOPE_BYTES: usize = 2 * 1024 * 1024;

pub const APP_ID: &str = "com.attson.image";
pub const HOST_API: &str = "2.0.0";
pub const DATA_API: &str = "1.0.0";
pub const SERVICE_API: &str = "1.0.0";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutRegistrationFailure {
    RegistrationFailed,
    RollbackFailed,
    UnregisterFailed,
}

impl ShortcutRegistrationFailure {
    pub fn message(self) -> &'static str {
        match self {
            Self::RegistrationFailed => "Image shortcut registration failed",
            Self::RollbackFailed => {
                "Image shortcut rollback failed; installed shortcuts are unknown"
            }
            Self::UnregisterFailed => {
                "Image shortcut unregistration failed; installed shortcuts are unknown"
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShortcutSnapshot {
    pub revision: u64,
    pub desired: crate::settings::ImageSettings,
    pub registration_error: Option<ShortcutRegistrationFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShortcutAcknowledgement {
    pub revision: u64,
    pub desired: crate::settings::ImageSettings,
    pub installed: Option<crate::settings::ImageSettings>,
    pub error: Option<ShortcutRegistrationFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShortcutAcknowledgementResult {
    pub applied: bool,
    pub state: ShortcutSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandshakeRequest {
    pub protocol_version: u32,
    pub app_id: String,
    pub client_id: String,
    pub request_id: String,
    pub host_api: String,
    pub data_api: String,
    pub service_api: String,
    pub data_directory: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceCapabilities {
    pub image_process: bool,
    pub image_capture: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceHandshakeResponse {
    pub protocol_version: u32,
    pub request_id: String,
    pub app_id: String,
    pub host_api: String,
    pub data_api: String,
    pub service_api: String,
    pub schema_version: u32,
    pub migration_state: String,
    pub lease_state: String,
    pub capabilities: ServiceCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum ServiceHandshake {
    #[serde(rename = "request")]
    Request(HandshakeRequest),
    #[serde(rename = "response")]
    Response(ServiceHandshakeResponse),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ErrorEnvelope {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl From<ServiceError> for ErrorEnvelope {
    fn from(error: ServiceError) -> Self {
        Self {
            code: error.code.into(),
            message: error.message,
            retryable: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum ServiceReply {
    #[serde(rename = "handshake")]
    Handshake(ServiceHandshakeResponse),
    #[serde(rename = "error")]
    Error {
        #[serde(rename = "requestId")]
        request_id: String,
        error: ErrorEnvelope,
    },
    #[serde(rename = "response")]
    Response {
        #[serde(rename = "requestId")]
        request_id: String,
        result: Value,
    },
    #[serde(rename = "event")]
    Event { event: Value },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum ServiceRequest {
    #[serde(rename = "shortcutState")]
    ShortcutState {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    #[serde(rename = "shortcutAck")]
    ShortcutAck {
        #[serde(rename = "requestId")]
        request_id: String,
        acknowledgement: ShortcutAcknowledgement,
    },
    #[serde(rename = "shutdown")]
    Shutdown {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    #[serde(rename = "resource")]
    Resource {
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(rename = "resourceId")]
        resource_id: String,
    },
    #[serde(rename = "selection")]
    Selection {
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(rename = "selectionKind")]
        selection_kind: String,
        path: std::path::PathBuf,
    },
    #[serde(rename = "request")]
    Request {
        #[serde(rename = "requestId")]
        request_id: String,
        method: String,
        #[serde(default)]
        params: Value,
    },
}

pub fn negotiate(
    request: &HandshakeRequest,
    expected_token: &str,
    expected_data_directory: &str,
) -> Result<ServiceHandshakeResponse, ServiceError> {
    if request.protocol_version != 1
        || request.app_id != APP_ID
        || request.client_id.trim().is_empty()
        || request.request_id.trim().is_empty()
        || request.data_directory != expected_data_directory
    {
        return Err(ServiceError::new(
            "IMAGE_SERVICE_REQUEST_INVALID",
            "Image service handshake request is invalid",
        ));
    }
    if request.token != expected_token {
        return Err(ServiceError::new(
            "IMAGE_SERVICE_AUTH_FAILED",
            "Service authentication failed",
        ));
    }
    if !compatible(&request.host_api, HOST_API)
        || !compatible(&request.data_api, DATA_API)
        || !compatible(&request.service_api, SERVICE_API)
    {
        return Err(ServiceError::new(
            "IMAGE_SERVICE_VERSION_UNSUPPORTED",
            "Client and service API versions are incompatible",
        ));
    }
    Ok(ServiceHandshakeResponse {
        protocol_version: 1,
        request_id: request.request_id.clone(),
        app_id: APP_ID.into(),
        host_api: HOST_API.into(),
        data_api: DATA_API.into(),
        service_api: SERVICE_API.into(),
        schema_version: 1,
        migration_state: "ready".into(),
        lease_state: "owner".into(),
        capabilities: ServiceCapabilities {
            image_process: true,
            image_capture: true,
        },
    })
}

fn compatible(requested: &str, current: &str) -> bool {
    if requested == current {
        return true;
    }
    let Some((major, _)) = current.split_once('.') else {
        return false;
    };
    requested == format!("{major}.x")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceError {
    pub code: &'static str,
    pub message: String,
}

impl ServiceError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into().chars().take(512).collect(),
        }
    }
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ServiceError {}

impl From<crate::ImageError> for ServiceError {
    fn from(error: crate::ImageError) -> Self {
        Self::new(error.code, error.message)
    }
}
impl From<crate::ImageError> for ErrorEnvelope {
    fn from(error: crate::ImageError) -> Self {
        ServiceError::from(error).into()
    }
}
