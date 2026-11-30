use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use fs2::FileExt;
use serde::Serialize;
use tokio::time::{sleep, Instant};

use crate::{read_endpoint, ServiceClient, ServiceClientError};

const READINESS_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSupervisorError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl ServiceSupervisorError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into().chars().take(512).collect(),
            retryable: false,
        }
    }
}

impl std::fmt::Display for ServiceSupervisorError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ServiceSupervisorError {}

impl From<ServiceClientError> for ServiceSupervisorError {
    fn from(error: ServiceClientError) -> Self {
        Self {
            code: error.code,
            message: error.message,
            retryable: error.retryable,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ServiceLaunchSpec {
    pub endpoint_path: PathBuf,
    pub data_directory: PathBuf,
    pub service_version: String,
}

pub trait ServiceProcess: Send {
    fn try_exit(&mut self) -> io::Result<Option<i32>>;
}

pub trait ServiceLauncher: Send + Sync {
    fn launch(
        &self,
        spec: &ServiceLaunchSpec,
    ) -> Result<Box<dyn ServiceProcess>, ServiceSupervisorError>;
}

pub struct CommandServiceLauncher {
    executable: PathBuf,
}

impl CommandServiceLauncher {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }
}

impl ServiceLauncher for CommandServiceLauncher {
    fn launch(
        &self,
        spec: &ServiceLaunchSpec,
    ) -> Result<Box<dyn ServiceProcess>, ServiceSupervisorError> {
        let child = Command::new(&self.executable)
            .arg("--endpoint")
            .arg(&spec.endpoint_path)
            .arg("--data-directory")
            .arg(&spec.data_directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| {
                ServiceSupervisorError::new(
                    "IMAGE_SERVICE_START_FAILED",
                    "Cannot start Image service",
                )
            })?;
        Ok(Box::new(ChildProcess(child)))
    }
}

struct ChildProcess(Child);

impl ServiceProcess for ChildProcess {
    fn try_exit(&mut self) -> io::Result<Option<i32>> {
        self.0
            .try_wait()
            .map(|status| status.map(|status| status.code().unwrap_or(-1)))
    }
}

pub struct ServiceSupervisor {
    endpoint_path: PathBuf,
    data_directory: PathBuf,
    client_id: String,
    service_version: String,
    startup_timeout: Duration,
    launcher: Arc<dyn ServiceLauncher>,
    process: Option<Box<dyn ServiceProcess>>,
}

impl ServiceSupervisor {
    pub fn new(
        endpoint_path: PathBuf,
        data_directory: PathBuf,
        executable: PathBuf,
        client_id: impl Into<String>,
        service_version: impl Into<String>,
        startup_timeout: Duration,
    ) -> Self {
        Self::with_launcher(
            endpoint_path,
            data_directory,
            client_id,
            service_version,
            startup_timeout,
            Arc::new(CommandServiceLauncher::new(executable)),
        )
    }

    pub fn with_launcher(
        endpoint_path: PathBuf,
        data_directory: PathBuf,
        client_id: impl Into<String>,
        service_version: impl Into<String>,
        startup_timeout: Duration,
        launcher: Arc<dyn ServiceLauncher>,
    ) -> Self {
        Self {
            endpoint_path,
            data_directory,
            client_id: client_id.into(),
            service_version: service_version.into(),
            startup_timeout,
            launcher,
            process: None,
        }
    }

    pub async fn connect(&mut self) -> Result<ServiceClient, ServiceSupervisorError> {
        let deadline = Instant::now() + self.startup_timeout;
        while self.endpoint_path.exists() {
            let failed_endpoint = match read_endpoint(&self.endpoint_path) {
                Ok(endpoint) => endpoint,
                Err(_) if !self.endpoint_path.exists() => continue,
                Err(error) => return Err(ServiceSupervisorError::new(error.code, error.message)),
            };
            match self.connect_client().await {
                Ok(client) => {
                    if self.ensure_endpoint_version().is_ok() {
                        return Ok(client);
                    }
                    client.shutdown().await?;
                    let deadline = Instant::now() + self.startup_timeout;
                    while self.endpoint_path.exists() {
                        if Instant::now() >= deadline {
                            return Err(ServiceSupervisorError::new(
                                "IMAGE_SERVICE_START_TIMEOUT",
                                "Image service replacement timed out",
                            ));
                        }
                        sleep(READINESS_POLL_INTERVAL).await;
                    }
                }
                Err(error) if is_stale_endpoint_error(&error.code) => {
                    remove_stale_endpoint(
                        &self.endpoint_path,
                        &self.data_directory,
                        &failed_endpoint,
                    )?;
                }
                Err(error) => return Err(error),
            }
            if Instant::now() >= deadline {
                return Err(ServiceSupervisorError::new(
                    "IMAGE_SERVICE_START_TIMEOUT",
                    "Image service recovery timed out",
                ));
            }
            if self.endpoint_path.exists() {
                sleep(READINESS_POLL_INTERVAL).await;
            }
        }
        let spec = ServiceLaunchSpec {
            endpoint_path: self.endpoint_path.clone(),
            data_directory: self.data_directory.clone(),
            service_version: self.service_version.clone(),
        };
        self.process = Some(self.launcher.launch(&spec)?);
        self.wait_until_ready().await
    }

    pub fn disconnect(&mut self) {
        self.process = None;
    }

    fn ensure_endpoint_version(&self) -> Result<(), ServiceSupervisorError> {
        let endpoint = read_endpoint(&self.endpoint_path)
            .map_err(|error| ServiceSupervisorError::new(error.code, error.message))?;
        if endpoint.service_version != self.service_version {
            return Err(ServiceSupervisorError::new(
                "IMAGE_SERVICE_VERSION_UNSUPPORTED",
                "Image service version does not match the client",
            ));
        }
        Ok(())
    }

    async fn connect_client(&mut self) -> Result<ServiceClient, ServiceSupervisorError> {
        ServiceClient::connect(
            &self.endpoint_path,
            &self.data_directory,
            self.client_id.clone(),
        )
        .await
        .map_err(Into::into)
    }

    async fn wait_until_ready(&mut self) -> Result<ServiceClient, ServiceSupervisorError> {
        let deadline = Instant::now() + self.startup_timeout;
        loop {
            if self.endpoint_path.exists() {
                match self.connect_client().await {
                    Ok(client) => {
                        self.ensure_endpoint_version()?;
                        return Ok(client);
                    }
                    Err(error) if is_stale_endpoint_error(&error.code) => {}
                    Err(error) => return Err(error),
                }
            }
            if let Some(exit_code) = self.process_exit_code()? {
                if self.data_directory.join("service.lock").exists() {
                    self.process = None;
                } else {
                    return Err(ServiceSupervisorError::new(
                        "IMAGE_SERVICE_START_FAILED",
                        format!("Image service exited before it became ready (status {exit_code})"),
                    ));
                }
            }
            if Instant::now() >= deadline {
                return Err(ServiceSupervisorError::new(
                    "IMAGE_SERVICE_START_TIMEOUT",
                    "Image service did not become ready before the startup timeout",
                ));
            }
            sleep(READINESS_POLL_INTERVAL).await;
        }
    }

    fn process_exit_code(&mut self) -> Result<Option<i32>, ServiceSupervisorError> {
        self.process
            .as_mut()
            .map(|process| process.try_exit())
            .transpose()
            .map(|status| status.flatten())
            .map_err(|_| {
                ServiceSupervisorError::new(
                    "IMAGE_SERVICE_START_FAILED",
                    "Cannot inspect Image service process",
                )
            })
    }
}

fn is_stale_endpoint_error(code: &str) -> bool {
    code == "IMAGE_SERVICE_NOT_RUNNING"
}

fn remove_stale_endpoint(
    path: &Path,
    data_directory: &Path,
    failed: &crate::Endpoint,
) -> Result<(), ServiceSupervisorError> {
    let lease_error = || {
        ServiceSupervisorError::new(
            "IMAGE_SERVICE_LEASE_FAILED",
            "Cannot coordinate Image service recovery",
        )
    };
    let lease = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data_directory.join("service.lock"))
        .map_err(|_| lease_error())?;
    match lease.try_lock_exclusive() {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
        Err(_) => return Err(lease_error()),
    }
    let current = match read_endpoint(path) {
        Ok(endpoint) => endpoint,
        Err(_) if !path.exists() => return Ok(()),
        Err(error) => return Err(ServiceSupervisorError::new(error.code, error.message)),
    };
    if current != *failed {
        return Ok(());
    }
    std::fs::remove_file(path).map_err(|_| {
        ServiceSupervisorError::new(
            "IMAGE_SERVICE_ENDPOINT_WRITE_FAILED",
            "Cannot remove stale Image service endpoint",
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{write_endpoint, Endpoint, ServiceServer};

    #[tokio::test]
    async fn stale_recovery_cannot_delete_a_replacement_published_after_connection_failure() {
        let root = tempfile::tempdir().unwrap();
        let endpoint_path = root.path().join("endpoint.json");
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        write_endpoint(
            &endpoint_path,
            &Endpoint {
                port,
                token: "failed-owner".into(),
                service_version: "old".into(),
            },
        )
        .unwrap();
        let failed = read_endpoint(&endpoint_path).unwrap();
        assert_eq!(
            ServiceClient::connect(&endpoint_path, root.path(), "recovering")
                .await
                .err()
                .unwrap()
                .code,
            "IMAGE_SERVICE_NOT_RUNNING"
        );
        let replacement = ServiceServer::bind(
            endpoint_path.clone(),
            root.path().into(),
            env!("CARGO_PKG_VERSION"),
        )
        .await
        .unwrap();
        let published = read_endpoint(&endpoint_path).unwrap();
        remove_stale_endpoint(&endpoint_path, root.path(), &failed).unwrap();
        assert_eq!(
            read_endpoint(&endpoint_path).unwrap(),
            published,
            "recovery resumed after the new owner published its endpoint"
        );
        drop(replacement);
    }

    #[test]
    fn stale_recovery_revalidates_the_failed_identity_even_without_a_live_lease() {
        let root = tempfile::tempdir().unwrap();
        let endpoint_path = root.path().join("endpoint.json");
        let failed = Endpoint {
            port: 1,
            token: "failed-owner".into(),
            service_version: "old".into(),
        };
        write_endpoint(&endpoint_path, &failed).unwrap();
        let replacement = Endpoint {
            port: 2,
            token: "replacement".into(),
            service_version: "new".into(),
        };
        write_endpoint(&endpoint_path, &replacement).unwrap();
        remove_stale_endpoint(&endpoint_path, root.path(), &failed).unwrap();
        assert_eq!(read_endpoint(&endpoint_path).unwrap(), replacement);
    }
}
