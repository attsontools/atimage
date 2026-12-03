use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use fs2::FileExt;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{tcp::OwnedWriteHalf, TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::transport::{
    negotiate, ErrorEnvelope, ServiceError, ServiceHandshake, ServiceReply, ServiceRequest,
};
use crate::{write_endpoint, Endpoint, ImageService};

const MAX_LINE_BYTES: usize = crate::transport::MAX_ENVELOPE_BYTES;
type PendingReplies = Arc<StdMutex<Option<usize>>>;

pub struct ServiceServer {
    listener: TcpListener,
    endpoint_path: PathBuf,
    data_directory: PathBuf,
    token: String,
    service: Arc<ImageService>,
    stop: Arc<Notify>,
    _lease: ServiceLease,
}

impl ServiceServer {
    pub async fn bind(
        endpoint_path: PathBuf,
        data_directory: PathBuf,
        service_version: impl Into<String>,
    ) -> Result<Self, ServiceError> {
        fs::create_dir_all(&data_directory).map_err(|_| lease_error())?;
        let token = Uuid::new_v4().to_string();
        let lease = ServiceLease::acquire(&data_directory, &token)?;
        cleanup_abandoned_work(&data_directory)?;
        let service = Arc::new(ImageService::with_system_dependencies(
            &data_directory,
            &token,
        )?);
        Self::bind_leased(
            endpoint_path,
            data_directory,
            service_version.into(),
            service,
            token,
            lease,
        )
        .await
    }

    pub async fn bind_with_service(
        endpoint_path: PathBuf,
        data_directory: PathBuf,
        service_version: impl Into<String>,
        service: Arc<ImageService>,
    ) -> Result<Self, ServiceError> {
        fs::create_dir_all(&data_directory).map_err(|_| lease_error())?;
        let token = Uuid::new_v4().to_string();
        let lease = ServiceLease::acquire(&data_directory, &token)?;
        Self::bind_leased(
            endpoint_path,
            data_directory,
            service_version.into(),
            service,
            token,
            lease,
        )
        .await
    }

    async fn bind_leased(
        endpoint_path: PathBuf,
        data_directory: PathBuf,
        service_version: String,
        service: Arc<ImageService>,
        token: String,
        lease: ServiceLease,
    ) -> Result<Self, ServiceError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|_| start_error())?;
        let port = listener.local_addr().map_err(|_| start_error())?.port();
        write_endpoint(
            &endpoint_path,
            &Endpoint {
                port,
                token: token.clone(),
                service_version: service_version.into(),
            },
        )?;
        Ok(Self {
            listener,
            endpoint_path,
            data_directory,
            token,
            service,
            stop: Arc::new(Notify::new()),
            _lease: lease,
        })
    }

    pub fn stop_handle(&self) -> Arc<Notify> {
        self.stop.clone()
    }

    pub async fn run(self) -> Result<(), ServiceError> {
        let mut connections = JoinSet::new();
        let pending_replies = Arc::new(StdMutex::new(Some(0)));
        let mut recovery = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                _ = self.stop.notified() => break,
                _ = recovery.tick() => {
                    let mut pending = pending_replies.lock().map_err(|_| start_error())?;
                    if *pending == Some(0)
                        && self.service.retire_for_permission_refresh()? {
                        *pending = None;
                        break;
                    }
                }
                accepted = self.listener.accept() => {
                    let (stream, _) = accepted.map_err(|_| ServiceError::new(
                        "IMAGE_SERVICE_ACCEPT_FAILED",
                        "Cannot accept service connection",
                    ))?;
                    connections.spawn(handle_connection(
                        stream,
                        self.service.clone(),
                        self.token.clone(),
                        self.data_directory.to_string_lossy().into_owned(),
                        self.stop.clone(),
                        pending_replies.clone(),
                    ));
                }
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
        connections.abort_all();
        while connections.join_next().await.is_some() {}
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || service.shutdown())
            .await
            .map_err(|_| start_error())??;
        let _ = fs::remove_file(&self.endpoint_path);
        Ok(())
    }
}

async fn handle_connection(
    stream: TcpStream,
    service: Arc<ImageService>,
    token: String,
    data_directory: String,
    stop: Arc<Notify>,
    pending_replies: PendingReplies,
) -> Result<(), ServiceError> {
    let (reader, writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let writer = Arc::new(Mutex::new(writer));
    let mut line = Vec::new();
    read_line(&mut reader, &mut line).await?;
    let handshake = serde_json::from_slice::<ServiceHandshake>(&line)
        .map_err(|_| invalid_request("Cannot decode service handshake"))?;
    let request = match handshake {
        ServiceHandshake::Request(request) => request,
        ServiceHandshake::Response(_) => {
            return Err(invalid_request("Expected handshake request"));
        }
    };
    let response = match negotiate(&request, &token, &data_directory) {
        Ok(response) => ServiceReply::Handshake(response),
        Err(error) => {
            write_reply(
                &writer,
                &ServiceReply::Error {
                    request_id: request.request_id,
                    error: error.into(),
                },
            )
            .await?;
            return Ok(());
        }
    };
    write_reply(&writer, &response).await?;

    let mut events = service.subscribe();
    service.emit_handshake_events()?;
    let event_writer = writer.clone();
    let event_task = tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if write_reply(&event_writer, &ServiceReply::Event { event })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let _event_guard = AbortOnDrop(event_task.abort_handle());
    let mut requests = JoinSet::new();
    let result = serve_requests(
        &mut reader,
        &writer,
        service,
        &mut requests,
        stop,
        pending_replies,
    )
    .await;
    event_task.abort();
    let _ = event_task.await;
    requests.abort_all();
    while requests.join_next().await.is_some() {}
    result
}

async fn serve_requests<R>(
    reader: &mut R,
    writer: &Arc<Mutex<OwnedWriteHalf>>,
    service: Arc<ImageService>,
    requests: &mut JoinSet<()>,
    stop: Arc<Notify>,
    pending_replies: PendingReplies,
) -> Result<(), ServiceError>
where
    R: AsyncBufRead + Unpin,
{
    let mut line = Vec::new();
    loop {
        line.clear();
        match read_line(reader, &mut line).await {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(error) => return Err(error),
        }
        let request = match serde_json::from_slice::<ServiceRequest>(&line) {
            Ok(request) => request,
            Err(_) => {
                write_reply(
                    writer,
                    &ServiceReply::Error {
                        request_id: String::new(),
                        error: ErrorEnvelope {
                            code: "IMAGE_SERVICE_REQUEST_INVALID".into(),
                            message: "Cannot decode service request".into(),
                            retryable: false,
                        },
                    },
                )
                .await?;
                return Err(invalid_request("Cannot decode service request"));
            }
        };
        let (request_id, operation) = match request {
            ServiceRequest::ShortcutState { request_id } => (
                request_id,
                Box::new(move |service: &ImageService| {
                    service.shortcut_state().and_then(|state| {
                        serde_json::to_value(state).map_err(|_| {
                            crate::ImageError::new(
                                "IMAGE_SERVICE_FAILED",
                                "Cannot encode shortcut state",
                            )
                        })
                    })
                })
                    as Box<
                        dyn FnOnce(&ImageService) -> Result<serde_json::Value, crate::ImageError>
                            + Send,
                    >,
            ),
            ServiceRequest::ShortcutAck {
                request_id,
                acknowledgement,
            } => (
                request_id,
                Box::new(move |service: &ImageService| {
                    service
                        .acknowledge_shortcuts(acknowledgement)
                        .and_then(|state| {
                            serde_json::to_value(state).map_err(|_| {
                                crate::ImageError::new(
                                    "IMAGE_SERVICE_FAILED",
                                    "Cannot encode shortcut acknowledgement",
                                )
                            })
                        })
                }) as _,
            ),
            ServiceRequest::Shutdown { request_id } => {
                write_reply(
                    writer,
                    &ServiceReply::Response {
                        request_id,
                        result: serde_json::Value::Null,
                    },
                )
                .await?;
                stop.notify_one();
                return Ok(());
            }
            ServiceRequest::Request {
                request_id,
                method,
                params,
            } => (
                request_id,
                Box::new(move |service: &ImageService| service.request(&method, params))
                    as Box<
                        dyn FnOnce(&ImageService) -> Result<serde_json::Value, crate::ImageError>
                            + Send,
                    >,
            ),
            ServiceRequest::Resource {
                request_id,
                resource_id,
            } => (
                request_id,
                Box::new(move |service: &ImageService| service.resource_descriptor(&resource_id))
                    as _,
            ),
            ServiceRequest::Selection {
                request_id,
                selection_kind,
                path,
            } => (
                request_id,
                Box::new(move |service: &ImageService| {
                    service
                        .grant_selection(&selection_kind, path)
                        .map(serde_json::Value::String)
                }) as _,
            ),
        };
        if request_id.trim().is_empty() || request_id.len() > 256 {
            return Err(invalid_request("Invalid request identifier"));
        }
        let service = service.clone();
        let writer = writer.clone();
        let pending_reply = PendingReply::begin(&pending_replies)?;
        requests.spawn(async move {
            let _pending_reply = pending_reply;
            let error_request_id = request_id.clone();
            let reply = match tokio::task::spawn_blocking(move || operation(&service))
                .await
                .unwrap_or_else(|_| {
                    Err(crate::ImageError::new(
                        "IMAGE_SERVICE_FAILED",
                        "Image service operation failed",
                    ))
                }) {
                Ok(result) => ServiceReply::Response { request_id, result },
                Err(error) => ServiceReply::Error {
                    request_id,
                    error: error.into(),
                },
            };
            if let Err(error) = write_reply(&writer, &reply).await {
                if error.code == "IMAGE_SERVICE_RESPONSE_TOO_LARGE" {
                    let _ = write_reply(
                        &writer,
                        &ServiceReply::Error {
                            request_id: error_request_id,
                            error: error.into(),
                        },
                    )
                    .await;
                }
            }
        });
        while requests.try_join_next().is_some() {}
    }
}

struct PendingReply(PendingReplies);

impl PendingReply {
    fn begin(pending_replies: &PendingReplies) -> Result<Self, ServiceError> {
        let mut pending = pending_replies.lock().map_err(|_| start_error())?;
        let count = pending
            .as_mut()
            .ok_or_else(|| invalid_request("Image service is restarting"))?;
        *count += 1;
        Ok(Self(pending_replies.clone()))
    }
}

impl Drop for PendingReply {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.0.lock() {
            if let Some(count) = pending.as_mut() {
                *count -= 1;
            }
        }
    }
}

async fn read_line<R>(reader: &mut R, line: &mut Vec<u8>) -> Result<bool, ServiceError>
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
        let remaining = MAX_LINE_BYTES.saturating_add(1).saturating_sub(line.len());
        let consumed = chunk_len.min(remaining);
        line.extend_from_slice(&available[..consumed]);
        reader.consume(consumed);
        if line.len() > MAX_LINE_BYTES {
            return Err(ServiceError::new(
                "IMAGE_SERVICE_REQUEST_TOO_LARGE",
                "Service message exceeds 2 MiB",
            ));
        }
        if consumed == chunk_len && line.last() == Some(&b'\n') {
            return Ok(true);
        }
    }
}

async fn write_reply(
    writer: &Arc<Mutex<OwnedWriteHalf>>,
    reply: &ServiceReply,
) -> Result<(), ServiceError> {
    let mut bytes = serde_json::to_vec(reply).map_err(|_| {
        ServiceError::new(
            "IMAGE_SERVICE_RESPONSE_INVALID",
            "Cannot encode service response",
        )
    })?;
    if bytes.len() + 1 > MAX_LINE_BYTES {
        return Err(ServiceError::new(
            "IMAGE_SERVICE_RESPONSE_TOO_LARGE",
            "Service message exceeds 2 MiB",
        ));
    }
    bytes.push(b'\n');
    writer
        .lock()
        .await
        .write_all(&bytes)
        .await
        .map_err(|_| disconnected())
}

struct ServiceLease {
    file: File,
}

impl ServiceLease {
    fn acquire(data_directory: &Path, token: &str) -> Result<Self, ServiceError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(data_directory, fs::Permissions::from_mode(0o700))
                .map_err(|_| lease_error())?;
        }
        let path = data_directory.join("service.lock");
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|_| lease_error())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| lease_error())?;
        }
        file.try_lock_exclusive().map_err(|_| {
            ServiceError::new(
                "IMAGE_SERVICE_ALREADY_RUNNING",
                "Image service is already running",
            )
        })?;
        file.set_len(0).map_err(|_| lease_error())?;
        writeln!(file, "{token}\n{}", std::process::id()).map_err(|_| lease_error())?;
        file.sync_all().map_err(|_| lease_error())?;
        Ok(Self { file })
    }
}

impl Drop for ServiceLease {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn start_error() -> ServiceError {
    ServiceError::new("IMAGE_SERVICE_START_FAILED", "Cannot start Image service")
}

fn cleanup_abandoned_work(root: &Path) -> Result<(), ServiceError> {
    let error = || {
        ServiceError::new(
            "IMAGE_SERVICE_RECOVERY_FAILED",
            "Cannot recover Image service working files",
        )
    };
    for directory in [
        "resources",
        "blob-uploads",
        "recording-work",
        "capture-work",
    ] {
        let path = root.join(directory);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(error())
            }
            Ok(_) => {}
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(error()),
        }
        for entry in fs::read_dir(path).map_err(|_| error())? {
            let entry = entry.map_err(|_| error())?;
            let kind = entry.file_type().map_err(|_| error())?;
            if kind.is_file() || kind.is_symlink() {
                fs::remove_file(entry.path()).map_err(|_| error())?;
            }
        }
    }
    Ok(())
}

fn lease_error() -> ServiceError {
    ServiceError::new(
        "IMAGE_SERVICE_LEASE_FAILED",
        "Cannot acquire Image service lease",
    )
}

fn invalid_request(message: &'static str) -> ServiceError {
    ServiceError::new("IMAGE_SERVICE_REQUEST_INVALID", message)
}

fn disconnected() -> ServiceError {
    ServiceError::new(
        "IMAGE_SERVICE_DISCONNECTED",
        "Image service connection was closed",
    )
}

struct AbortOnDrop(tokio::task::AbortHandle);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Drop for ServiceServer {
    fn drop(&mut self) {
        let _ = self.service.shutdown();
        if crate::read_endpoint(&self.endpoint_path)
            .is_ok_and(|endpoint| endpoint.token == self.token)
        {
            let _ = fs::remove_file(&self.endpoint_path);
        }
    }
}
