use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{tcp::OwnedWriteHalf, TcpStream};
use tokio::sync::{broadcast, oneshot, Mutex as AsyncMutex};
use tokio::task::AbortHandle;
use tokio::time::timeout;
use uuid::Uuid;

use crate::{
    read_endpoint, HandshakeRequest, ServiceHandshake, ServiceReply, ServiceRequest, APP_ID,
    DATA_API, HOST_API, SERVICE_API,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceClientError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl ServiceClientError {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into().chars().take(512).collect(),
            retryable: false,
        }
    }
}

impl std::fmt::Display for ServiceClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ServiceClientError {}

type PendingResult = Result<Value, ServiceClientError>;

#[derive(Default)]
struct ClientState {
    pending: HashMap<String, oneshot::Sender<PendingResult>>,
    disconnected: Option<ServiceClientError>,
}

pub struct ServiceClient {
    writer: Arc<AsyncMutex<OwnedWriteHalf>>,
    state: Arc<Mutex<ClientState>>,
    events: broadcast::Sender<Value>,
    replay: Arc<Mutex<HashMap<String, Value>>>,
    reader_task: AbortHandle,
}

impl ServiceClient {
    pub async fn connect(
        endpoint_path: &Path,
        data_directory: &Path,
        client_id: impl Into<String>,
    ) -> Result<Self, ServiceClientError> {
        let endpoint = read_endpoint(endpoint_path)
            .map_err(|error| ServiceClientError::new(error.code, error.message))?;
        let stream = TcpStream::connect(("127.0.0.1", endpoint.port))
            .await
            .map_err(|error| {
                let code = if error.kind() == std::io::ErrorKind::ConnectionRefused {
                    "IMAGE_SERVICE_NOT_RUNNING"
                } else {
                    "IMAGE_SERVICE_CONNECT_FAILED"
                };
                ServiceClientError::new(code, "Cannot connect to Image service")
            })?;
        let (reader, mut writer) = stream.into_split();
        let request_id = Uuid::new_v4().to_string();
        write_json_line(
            &mut writer,
            &ServiceHandshake::Request(HandshakeRequest {
                protocol_version: 1,
                app_id: APP_ID.into(),
                client_id: client_id.into(),
                request_id: request_id.clone(),
                host_api: "2.x".into(),
                data_api: "1.x".into(),
                service_api: "1.x".into(),
                data_directory: data_directory.to_string_lossy().into_owned(),
                token: endpoint.token,
            }),
        )
        .await?;
        let mut reader = BufReader::new(reader);
        let mut line = Vec::new();
        let received = timeout(
            Duration::from_secs(10),
            read_client_line(&mut reader, &mut line),
        )
        .await
        .map_err(|_| {
            ServiceClientError::new(
                "IMAGE_SERVICE_HANDSHAKE_TIMEOUT",
                "Image service handshake timed out",
            )
        })??;
        if !received {
            return Err(ServiceClientError::new(
                "IMAGE_SERVICE_HANDSHAKE_FAILED",
                "Image service closed during handshake",
            ));
        }
        match serde_json::from_slice::<ServiceReply>(&line).map_err(|_| {
            ServiceClientError::new(
                "IMAGE_SERVICE_HANDSHAKE_FAILED",
                "Cannot decode Image service handshake",
            )
        })? {
            ServiceReply::Handshake(response)
                if response.protocol_version == 1
                    && response.schema_version == 1
                    && response.migration_state == "ready"
                    && response.lease_state == "owner"
                    && response.capabilities.image_process
                    && response.capabilities.image_capture
                    && response.request_id == request_id
                    && response.app_id == APP_ID
                    && response.host_api == HOST_API
                    && response.data_api == DATA_API
                    && response.service_api == SERVICE_API => {}
            ServiceReply::Error { error, .. } => {
                return Err(ServiceClientError {
                    code: error.code,
                    message: error.message,
                    retryable: error.retryable,
                });
            }
            _ => {
                return Err(ServiceClientError::new(
                    "IMAGE_SERVICE_HANDSHAKE_FAILED",
                    "Unexpected Image service handshake response",
                ));
            }
        }
        let state = Arc::new(Mutex::new(ClientState::default()));
        let (events, _) = broadcast::channel(256);
        let replay = Arc::new(Mutex::new(HashMap::new()));
        let reader_task = tokio::spawn(read_replies(
            reader,
            state.clone(),
            events.clone(),
            replay.clone(),
        ))
        .abort_handle();
        Ok(Self {
            writer: Arc::new(AsyncMutex::new(writer)),
            state,
            events,
            replay,
            reader_task,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        let receiver = self.events.subscribe();
        for event in self
            .replay
            .lock()
            .expect("event cache mutex poisoned")
            .values()
        {
            let _ = self.events.send(event.clone());
        }
        receiver
    }

    pub fn replay_events(&self) -> Vec<Value> {
        self.replay
            .lock()
            .expect("event cache mutex poisoned")
            .values()
            .cloned()
            .collect()
    }

    pub async fn request(
        &self,
        method: impl Into<String>,
        params: Value,
    ) -> Result<Value, ServiceClientError> {
        let request_id = Uuid::new_v4().to_string();
        let request = ServiceRequest::Request {
            request_id: request_id.clone(),
            method: method.into(),
            params,
        };
        self.send_request(request_id, request).await
    }

    pub fn is_connected(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.disconnected.is_none())
    }

    pub async fn shutdown(&self) -> Result<(), ServiceClientError> {
        let request_id = Uuid::new_v4().to_string();
        self.send_request(request_id.clone(), ServiceRequest::Shutdown { request_id })
            .await
            .map(|_| ())
    }

    pub async fn shortcut_state(
        &self,
    ) -> Result<crate::transport::ShortcutSnapshot, ServiceClientError> {
        let request_id = Uuid::new_v4().to_string();
        let value = self
            .send_request(
                request_id.clone(),
                ServiceRequest::ShortcutState { request_id },
            )
            .await?;
        serde_json::from_value(value).map_err(|_| {
            ServiceClientError::new("IMAGE_SHORTCUT_ACK_INVALID", "Invalid shortcut state")
        })
    }

    pub async fn acknowledge_shortcuts(
        &self,
        acknowledgement: crate::transport::ShortcutAcknowledgement,
    ) -> Result<crate::transport::ShortcutAcknowledgementResult, ServiceClientError> {
        let request_id = Uuid::new_v4().to_string();
        let value = self
            .send_request(
                request_id.clone(),
                ServiceRequest::ShortcutAck {
                    request_id,
                    acknowledgement,
                },
            )
            .await?;
        serde_json::from_value(value).map_err(|_| {
            ServiceClientError::new(
                "IMAGE_SHORTCUT_ACK_INVALID",
                "Invalid shortcut acknowledgement",
            )
        })
    }

    pub async fn resource(&self, id: &str) -> Result<Value, ServiceClientError> {
        let request_id = Uuid::new_v4().to_string();
        self.send_request(
            request_id.clone(),
            ServiceRequest::Resource {
                request_id,
                resource_id: id.into(),
            },
        )
        .await
    }

    pub async fn grant_selection(
        &self,
        kind: &str,
        path: &Path,
    ) -> Result<String, ServiceClientError> {
        let request_id = Uuid::new_v4().to_string();
        self.send_request(
            request_id.clone(),
            ServiceRequest::Selection {
                request_id,
                selection_kind: kind.into(),
                path: path.to_path_buf(),
            },
        )
        .await?
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            ServiceClientError::new("IMAGE_SELECTION_INVALID", "Invalid selection response")
        })
    }

    async fn send_request(
        &self,
        request_id: String,
        request: ServiceRequest,
    ) -> Result<Value, ServiceClientError> {
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state.lock().expect("client state mutex poisoned");
            if let Some(error) = &state.disconnected {
                return Err(error.clone());
            }
            state.pending.insert(request_id.clone(), sender);
        }
        if let Err(error) = write_json_line(&mut *self.writer.lock().await, &request).await {
            self.state
                .lock()
                .expect("client state mutex poisoned")
                .pending
                .remove(&request_id);
            return Err(error);
        }
        match timeout(Duration::from_secs(500), receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(disconnected()),
            Err(_) => {
                self.state
                    .lock()
                    .expect("client state mutex poisoned")
                    .pending
                    .remove(&request_id);
                Err(ServiceClientError::new(
                    "IMAGE_SERVICE_REQUEST_TIMEOUT",
                    "Image service request timed out",
                ))
            }
        }
    }
}

impl Drop for ServiceClient {
    fn drop(&mut self) {
        self.reader_task.abort();
    }
}

async fn read_replies(
    mut reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    state: Arc<Mutex<ClientState>>,
    events: broadcast::Sender<Value>,
    replay: Arc<Mutex<HashMap<String, Value>>>,
) {
    let mut line = Vec::new();
    let error = loop {
        line.clear();
        match read_client_line(&mut reader, &mut line).await {
            Ok(false) => break disconnected(),
            Err(error) => break error,
            Ok(true) => {}
        }
        let reply = match serde_json::from_slice::<ServiceReply>(&line) {
            Ok(reply) => reply,
            Err(_) => {
                break ServiceClientError::new(
                    "IMAGE_SERVICE_RESPONSE_INVALID",
                    "Cannot decode Image service response",
                );
            }
        };
        match reply {
            ServiceReply::Response { request_id, result } => {
                if let Some(sender) = state
                    .lock()
                    .expect("client state mutex poisoned")
                    .pending
                    .remove(&request_id)
                {
                    let _ = sender.send(Ok(result));
                }
            }
            ServiceReply::Error { request_id, error } => {
                if let Some(sender) = state
                    .lock()
                    .expect("client state mutex poisoned")
                    .pending
                    .remove(&request_id)
                {
                    let _ = sender.send(Err(ServiceClientError {
                        code: error.code,
                        message: error.message,
                        retryable: error.retryable,
                    }));
                }
            }
            ServiceReply::Handshake(_) => {
                break ServiceClientError::new(
                    "IMAGE_SERVICE_RESPONSE_INVALID",
                    "Unexpected handshake response",
                );
            }
            ServiceReply::Event { event } => {
                if let Some(kind @ ("host.shortcuts.sync" | "image.recording.completed")) =
                    event["type"].as_str()
                {
                    replay
                        .lock()
                        .expect("event cache mutex poisoned")
                        .insert(kind.into(), event.clone());
                }
                let _ = events.send(event);
            }
        }
    };
    replay.lock().expect("event cache mutex poisoned").clear();
    let _ = events.send(serde_json::json!({"type":"host.shortcuts.sync", "entries":[]}));
    let senders = {
        let mut state = state.lock().expect("client state mutex poisoned");
        state.disconnected = Some(error.clone());
        state
            .pending
            .drain()
            .map(|(_, sender)| sender)
            .collect::<Vec<_>>()
    };
    for sender in senders {
        let _ = sender.send(Err(error.clone()));
    }
}

async fn read_client_line<R>(reader: &mut R, line: &mut Vec<u8>) -> Result<bool, ServiceClientError>
where
    R: AsyncBufRead + Unpin,
{
    loop {
        let available = reader.fill_buf().await.map_err(|_| disconnected())?;
        if available.is_empty() {
            return Ok(!line.is_empty());
        }
        let chunk_len = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|position| position + 1)
            .unwrap_or(available.len());
        let remaining = (crate::transport::MAX_ENVELOPE_BYTES)
            .saturating_add(1)
            .saturating_sub(line.len());
        let consumed = chunk_len.min(remaining);
        line.extend_from_slice(&available[..consumed]);
        reader.consume(consumed);
        if line.len() > crate::transport::MAX_ENVELOPE_BYTES {
            return Err(ServiceClientError::new(
                "IMAGE_SERVICE_RESPONSE_TOO_LARGE",
                "Image service response exceeds 2 MiB",
            ));
        }
        if consumed == chunk_len && line.last() == Some(&b'\n') {
            return Ok(true);
        }
    }
}

async fn write_json_line<T: serde::Serialize>(
    writer: &mut OwnedWriteHalf,
    value: &T,
) -> Result<(), ServiceClientError> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| {
        ServiceClientError::new(
            "IMAGE_SERVICE_REQUEST_INVALID",
            "Cannot encode Image service request",
        )
    })?;
    if bytes.len() + 1 > crate::transport::MAX_ENVELOPE_BYTES {
        return Err(ServiceClientError::new(
            "IMAGE_SERVICE_REQUEST_TOO_LARGE",
            "Image service request exceeds 2 MiB",
        ));
    }
    bytes.push(b'\n');
    writer.write_all(&bytes).await.map_err(|_| disconnected())
}

fn disconnected() -> ServiceClientError {
    ServiceClientError::new(
        "IMAGE_SERVICE_DISCONNECTED",
        "Image service connection was closed",
    )
}
