use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};

use crate::models::{PublicResource, ResourceMime};
use crate::protocol::{
    recording_mime_matches, RecordingExtension, RecordingFileAppendParams,
    RecordingFileBeginParams, RecordingFileFinishParams,
};
use crate::resources::ResourceRegistry;
use crate::ImageError;

const MAX_CHUNK_BYTES: usize = 1024 * 1024;
const MAX_RECORDING_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const RESOURCE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

struct PendingRecording {
    path: PathBuf,
    file: Box<dyn RecordingChunkFile>,
    mime: ResourceMime,
    extension: RecordingExtension,
    next_sequence: u32,
    bytes_written: u64,
    hasher: Sha256,
}

pub struct RecordingChunkStore {
    work_root: PathBuf,
    sessions: Mutex<HashMap<String, PendingRecording>>,
    resources: Arc<ResourceRegistry>,
    file_factory: Arc<dyn RecordingChunkFileFactory>,
}

pub trait RecordingChunkFile: Write + Send {
    fn sync_all(&mut self) -> io::Result<()>;
}

impl RecordingChunkFile for File {
    fn sync_all(&mut self) -> io::Result<()> {
        File::sync_all(self)
    }
}

pub trait RecordingChunkFileFactory: Send + Sync {
    fn create(&self, path: &Path) -> io::Result<Box<dyn RecordingChunkFile>>;
}

struct SystemRecordingChunkFileFactory;

impl RecordingChunkFileFactory for SystemRecordingChunkFileFactory {
    fn create(&self, path: &Path) -> io::Result<Box<dyn RecordingChunkFile>> {
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map(|file| Box::new(file) as Box<dyn RecordingChunkFile>)
    }
}

impl RecordingChunkStore {
    pub fn new(
        root: impl AsRef<Path>,
        resources: Arc<ResourceRegistry>,
    ) -> Result<Self, ImageError> {
        Self::with_file_factory(root, resources, Arc::new(SystemRecordingChunkFileFactory))
    }

    pub fn with_file_factory(
        root: impl AsRef<Path>,
        resources: Arc<ResourceRegistry>,
        file_factory: Arc<dyn RecordingChunkFileFactory>,
    ) -> Result<Self, ImageError> {
        let work_root = root.as_ref().join("recording-work");
        fs::create_dir_all(&work_root).map_err(|_| io_error())?;
        Ok(Self {
            work_root,
            sessions: Mutex::new(HashMap::new()),
            resources,
            file_factory,
        })
    }

    pub fn begin(&self, params: RecordingFileBeginParams) -> Result<String, ImageError> {
        let (mime, extension) = match params.extension {
            RecordingExtension::Webm if recording_mime_matches(&params.mime, "video/webm") => {
                (ResourceMime::Webm, RecordingExtension::Webm)
            }
            RecordingExtension::Mp4 if recording_mime_matches(&params.mime, "video/mp4") => {
                (ResourceMime::Mp4, RecordingExtension::Mp4)
            }
            _ => return Err(content_error()),
        };
        let mut sessions = self.sessions.lock().map_err(|_| io_error())?;
        if !sessions.is_empty() {
            return Err(ImageError::new(
                "IMAGE_RECORDING_ACTIVE",
                "Another recording is already active",
            ));
        }
        let session_id = uuid::Uuid::new_v4().to_string();
        let path = self
            .work_root
            .join(format!("{}.part", uuid::Uuid::new_v4()));
        let file = self.file_factory.create(&path).map_err(|_| io_error())?;
        sessions.insert(
            session_id.clone(),
            PendingRecording {
                path,
                file,
                mime,
                extension,
                next_sequence: 0,
                bytes_written: 0,
                hasher: Sha256::new(),
            },
        );
        Ok(session_id)
    }

    pub fn append(&self, params: RecordingFileAppendParams) -> Result<u64, ImageError> {
        let bytes = STANDARD
            .decode(params.base64.as_bytes())
            .map_err(|_| chunk_error("IMAGE_RECORDING_CHUNK_INVALID"))?;
        if bytes.len() > MAX_CHUNK_BYTES {
            return Err(chunk_error("IMAGE_RECORDING_CHUNK_TOO_LARGE"));
        }
        let mut sessions = self.sessions.lock().map_err(|_| io_error())?;
        let pending = sessions
            .get_mut(&params.session_id)
            .ok_or_else(session_error)?;
        if params.sequence != pending.next_sequence {
            return Err(chunk_error("IMAGE_RECORDING_CHUNK_SEQUENCE_INVALID"));
        }
        if pending.bytes_written.saturating_add(bytes.len() as u64) > MAX_RECORDING_BYTES {
            return Err(chunk_error("IMAGE_RECORDING_TOO_LARGE"));
        }
        if pending.file.write_all(&bytes).is_err() {
            let pending = sessions.remove(&params.session_id).expect("session exists");
            drop(pending.file);
            let _ = fs::remove_file(pending.path);
            return Err(io_error());
        }
        pending.hasher.update(&bytes);
        pending.bytes_written += bytes.len() as u64;
        pending.next_sequence = pending.next_sequence.saturating_add(1);
        Ok(pending.bytes_written)
    }

    pub fn finish(
        &self,
        params: RecordingFileFinishParams,
        now_ms: u64,
    ) -> Result<PublicResource, ImageError> {
        let mut pending = self
            .sessions
            .lock()
            .map_err(|_| io_error())?
            .remove(&params.session_id)
            .ok_or_else(session_error)?;
        let destination = self.resources.resource_root().join(format!(
            "{}.{}",
            uuid::Uuid::new_v4(),
            pending.mime.extension()
        ));
        let result = (|| {
            if params.extension != pending.extension {
                return Err(content_error());
            }
            if params.byte_length != pending.bytes_written {
                return Err(ImageError::new(
                    "IMAGE_RECORDING_LENGTH_MISMATCH",
                    "Recording length does not match",
                ));
            }
            let digest = hex::encode(pending.hasher.finalize());
            if digest != params.sha256 {
                return Err(ImageError::new(
                    "IMAGE_RECORDING_CHECKSUM_MISMATCH",
                    "Recording checksum does not match",
                ));
            }
            pending.file.flush().map_err(|_| io_error())?;
            pending.file.sync_all().map_err(|_| io_error())?;
            drop(pending.file);
            validate_container(&pending.path, pending.mime)?;
            fs::rename(&pending.path, &destination).map_err(|_| io_error())?;
            self.resources
                .register(&destination, pending.mime, now_ms, RESOURCE_TTL)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&pending.path);
            let _ = fs::remove_file(&destination);
        }
        result
    }

    pub fn cancel(&self, session_id: &str) -> Result<(), ImageError> {
        let pending = self
            .sessions
            .lock()
            .map_err(|_| io_error())?
            .remove(session_id)
            .ok_or_else(session_error)?;
        drop(pending.file);
        match fs::remove_file(pending.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(io_error()),
        }
    }

    pub fn shutdown(&self) -> Result<Vec<String>, ImageError> {
        let mut sessions = self.sessions.lock().map_err(|_| io_error())?;
        let mut interrupted = Vec::with_capacity(sessions.len());
        for (session_id, pending) in sessions.drain() {
            drop(pending.file);
            let _ = fs::remove_file(pending.path);
            interrupted.push(session_id);
        }
        Ok(interrupted)
    }

    pub fn has_active(&self) -> Result<bool, ImageError> {
        Ok(!self.sessions.lock().map_err(|_| io_error())?.is_empty())
    }
}

impl Drop for RecordingChunkStore {
    fn drop(&mut self) {
        if let Ok(sessions) = self.sessions.get_mut() {
            for (_, pending) in sessions.drain() {
                drop(pending.file);
                let _ = fs::remove_file(pending.path);
            }
        }
    }
}

fn validate_container(path: &Path, mime: ResourceMime) -> Result<(), ImageError> {
    let mut file = File::open(path).map_err(|_| io_error())?;
    validate_container_header(&mut file, mime)
}

pub fn validate_container_header(
    reader: &mut impl Read,
    mime: ResourceMime,
) -> Result<(), ImageError> {
    let mut bytes = [0_u8; 8];
    let mut length = 0;
    while length < bytes.len() {
        let read = reader.read(&mut bytes[length..]).map_err(|_| io_error())?;
        if read == 0 {
            break;
        }
        length += read;
    }
    let valid = match mime {
        ResourceMime::Webm => length >= 4 && bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        ResourceMime::Mp4 => length >= 8 && &bytes[4..8] == b"ftyp",
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(content_error())
    }
}

fn session_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_SESSION_INVALID",
        "Recording session is invalid",
    )
}

fn chunk_error(code: &'static str) -> ImageError {
    ImageError::new(code, "Recording chunk is invalid")
}

fn content_error() -> ImageError {
    ImageError::new(
        "IMAGE_RECORDING_CONTENT_INVALID",
        "Recording content is invalid",
    )
}

fn io_error() -> ImageError {
    ImageError::new("IMAGE_RECORDING_IO_FAILED", "Recording storage failed")
}
