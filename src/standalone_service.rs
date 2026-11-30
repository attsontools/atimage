use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use serde_json::Value;
use tokio::sync::{broadcast, Mutex, RwLock};

use crate::{ServiceClient, ServiceSupervisor, ServiceSupervisorError};

pub struct StandaloneService {
    generation: AtomicU64,
    supervisor: Mutex<ServiceSupervisor>,
    client: RwLock<Option<Arc<ServiceClient>>>,
}

impl StandaloneService {
    pub fn new(supervisor: ServiceSupervisor) -> Self {
        Self {
            generation: AtomicU64::new(0),
            supervisor: Mutex::new(supervisor),
            client: RwLock::new(None),
        }
    }

    pub async fn connect(&self) -> Result<(), ServiceSupervisorError> {
        let mut supervisor = self.supervisor.lock().await;
        if self
            .client
            .read()
            .await
            .as_ref()
            .is_some_and(|client| client.is_connected())
        {
            return Ok(());
        }
        let client = Arc::new(supervisor.connect().await?);
        *self.client.write().await = Some(client);
        self.generation.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub async fn request(
        &self,
        method: impl Into<String>,
        params: Value,
    ) -> Result<Value, ServiceSupervisorError> {
        self.connect().await?;
        let client = self.client.read().await.clone().ok_or_else(|| {
            ServiceSupervisorError::new(
                "IMAGE_SERVICE_NOT_CONNECTED",
                "Image service has not been connected",
            )
        })?;
        client.request(method, params).await.map_err(Into::into)
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub async fn resource(&self, id: &str) -> Result<Value, ServiceSupervisorError> {
        self.connected_client()
            .await?
            .resource(id)
            .await
            .map_err(Into::into)
    }

    pub async fn shortcut_state(
        &self,
    ) -> Result<crate::transport::ShortcutSnapshot, ServiceSupervisorError> {
        self.connected_client()
            .await?
            .shortcut_state()
            .await
            .map_err(Into::into)
    }

    pub async fn acknowledge_shortcuts(
        &self,
        acknowledgement: crate::transport::ShortcutAcknowledgement,
    ) -> Result<crate::transport::ShortcutAcknowledgementResult, ServiceSupervisorError> {
        self.connected_client()
            .await?
            .acknowledge_shortcuts(acknowledgement)
            .await
            .map_err(Into::into)
    }

    pub async fn grant_selection(
        &self,
        kind: &str,
        path: &std::path::Path,
    ) -> Result<String, ServiceSupervisorError> {
        self.connected_client()
            .await?
            .grant_selection(kind, path)
            .await
            .map_err(Into::into)
    }

    async fn connected_client(&self) -> Result<Arc<ServiceClient>, ServiceSupervisorError> {
        self.client.read().await.clone().ok_or_else(|| {
            ServiceSupervisorError::new(
                "IMAGE_SERVICE_NOT_CONNECTED",
                "Image service has not been connected",
            )
        })
    }

    pub async fn subscribe(&self) -> Result<broadcast::Receiver<Value>, ServiceSupervisorError> {
        self.client
            .read()
            .await
            .as_ref()
            .map(|client| client.subscribe())
            .ok_or_else(|| {
                ServiceSupervisorError::new(
                    "IMAGE_SERVICE_NOT_CONNECTED",
                    "Image service has not been connected",
                )
            })
    }

    pub async fn replay_events(&self) -> Result<Vec<Value>, ServiceSupervisorError> {
        Ok(self.connected_client().await?.replay_events())
    }

    pub async fn disconnect(&self) {
        *self.client.write().await = None;
        self.supervisor.lock().await.disconnect();
    }
}
