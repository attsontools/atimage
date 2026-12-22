use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::models::{PublicResource, ResourceId, ResourceMime};
use crate::ImageError;

#[derive(Debug, Clone)]
pub struct ResourceDescriptor {
    pub path: PathBuf,
    pub mime: ResourceMime,
    pub byte_length: u64,
    pub width: u32,
    pub height: u32,
    pub generation: String,
    pub expires_at_ms: u64,
}

pub struct ResourceRegistry {
    resource_root: PathBuf,
    generation: String,
    entries: Mutex<HashMap<ResourceId, ResourceEntry>>,
}

struct ResourceEntry {
    descriptor: ResourceDescriptor,
    state: ResourceState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResourceState {
    Active,
    Expired,
    Released,
}

impl ResourceRegistry {
    pub fn new(root: impl AsRef<Path>, generation: impl Into<String>) -> Result<Self, ImageError> {
        let resource_root = root.as_ref().join("resources");
        fs::create_dir_all(&resource_root).map_err(|_| resource_error())?;
        let resource_root = resource_root.canonicalize().map_err(|_| resource_error())?;
        Ok(Self {
            resource_root,
            generation: generation.into(),
            entries: Mutex::new(HashMap::new()),
        })
    }

    pub fn resource_root(&self) -> &Path {
        &self.resource_root
    }

    pub fn register<M: Into<ResourceMime>>(
        &self,
        path: impl AsRef<Path>,
        mime: M,
        now_ms: u64,
        ttl: Duration,
    ) -> Result<PublicResource, ImageError> {
        self.register_with_dimensions(path, mime, 0, 0, now_ms, ttl)
    }

    pub fn register_with_dimensions<M: Into<ResourceMime>>(
        &self,
        path: impl AsRef<Path>,
        mime: M,
        width: u32,
        height: u32,
        now_ms: u64,
        ttl: Duration,
    ) -> Result<PublicResource, ImageError> {
        self.cleanup_expired(now_ms)?;
        let mime = mime.into();
        let path = path.as_ref().canonicalize().map_err(|_| resource_error())?;
        if !path.starts_with(&self.resource_root) {
            return Err(resource_error());
        }
        let metadata = fs::metadata(&path).map_err(|_| resource_error())?;
        if !metadata.is_file() {
            return Err(resource_error());
        }
        let resource_id = ResourceId::from(uuid::Uuid::new_v4().to_string());
        let descriptor = ResourceDescriptor {
            path,
            mime,
            byte_length: metadata.len(),
            width,
            height,
            generation: self.generation.clone(),
            expires_at_ms: now_ms.saturating_add(ttl.as_millis().min(u128::from(u64::MAX)) as u64),
        };
        let public = PublicResource {
            resource_id: resource_id.clone(),
            mime,
            byte_length: descriptor.byte_length,
            width,
            height,
        };
        self.entries.lock().map_err(|_| resource_error())?.insert(
            resource_id,
            ResourceEntry {
                descriptor,
                state: ResourceState::Active,
            },
        );
        Ok(public)
    }

    pub fn resolve(
        &self,
        resource_id: &ResourceId,
        generation: &str,
        now_ms: u64,
    ) -> Result<ResourceDescriptor, ImageError> {
        let entries = self.entries.lock().map_err(|_| resource_error())?;
        let entry = entries.get(resource_id).ok_or_else(|| {
            ImageError::new("IMAGE_RESOURCE_NOT_FOUND", "Image resource was not found")
        })?;
        if entry.state == ResourceState::Released {
            return Err(ImageError::new(
                "IMAGE_RESOURCE_NOT_FOUND",
                "Image resource was not found",
            ));
        }
        let descriptor = &entry.descriptor;
        if descriptor.generation != generation {
            return Err(ImageError::new(
                "IMAGE_RESOURCE_STALE",
                "Image resource belongs to another generation",
            ));
        }
        if entry.state == ResourceState::Expired || now_ms > descriptor.expires_at_ms {
            return Err(ImageError::new(
                "IMAGE_RESOURCE_EXPIRED",
                "Image resource has expired",
            ));
        }
        Ok(descriptor.clone())
    }

    pub fn resolve_current(
        &self,
        resource_id: &ResourceId,
        now_ms: u64,
    ) -> Result<ResourceDescriptor, ImageError> {
        self.resolve(resource_id, &self.generation, now_ms)
    }

    pub(crate) fn has_entries(&self, now_ms: u64) -> Result<bool, ImageError> {
        self.cleanup_expired(now_ms)?;
        Ok(!self
            .entries
            .lock()
            .map_err(|_| resource_error())?
            .is_empty())
    }

    pub fn shutdown(&self) -> Result<(), ImageError> {
        let mut entries = self.entries.lock().map_err(|_| resource_error())?;
        for entry in entries.values_mut() {
            entry.state = ResourceState::Released;
        }
        cleanup_entries(&mut entries);
        if !entries.is_empty() {
            return Err(resource_error());
        }
        Ok(())
    }

    pub fn release(&self, resource_id: &ResourceId) -> Result<(), ImageError> {
        let mut entries = self.entries.lock().map_err(|_| resource_error())?;
        let Some(entry) = entries.get_mut(resource_id) else {
            return Ok(());
        };
        entry.state = ResourceState::Released;
        cleanup_entries(&mut entries);
        Ok(())
    }

    fn cleanup_expired(&self, now_ms: u64) -> Result<(), ImageError> {
        let mut entries = self.entries.lock().map_err(|_| resource_error())?;
        for entry in entries.values_mut() {
            if entry.state == ResourceState::Active && now_ms > entry.descriptor.expires_at_ms {
                entry.state = ResourceState::Expired;
            }
        }
        cleanup_entries(&mut entries);
        Ok(())
    }
}

fn cleanup_entries(entries: &mut HashMap<ResourceId, ResourceEntry>) {
    entries.retain(|_, entry| {
        if entry.state == ResourceState::Active {
            return true;
        }
        match fs::remove_file(&entry.descriptor.path) {
            Ok(()) => false,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => true,
        }
    });
}

fn resource_error() -> ImageError {
    ImageError::new("IMAGE_RESOURCE_INVALID", "Image resource is invalid")
}
