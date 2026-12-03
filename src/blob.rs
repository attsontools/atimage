use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use image::{ImageFormat, ImageReader};
use sha2::{Digest, Sha256};

use crate::models::{BlobSessionId, ImageMime, PublicResource};
use crate::protocol::{BlobAppendParams, BlobBeginParams, BlobFinishParams};
use crate::resources::ResourceRegistry;
use crate::ImageError;

const MAX_CHUNK_BYTES: usize = 512 * 1024;
const SESSION_TTL_MS: u64 = 5 * 60 * 1000;
const RESOURCE_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_DIMENSION: u32 = 32_768;
const MAX_PIXELS: u64 = 100_000_000;

struct BlobSession {
    path: PathBuf,
    mime: ImageMime,
    declared_length: u64,
    written: u64,
    next_sequence: u32,
    last_touched_ms: u64,
}

pub struct BlobStore {
    upload_root: PathBuf,
    sessions: Mutex<HashMap<BlobSessionId, BlobSession>>,
    resources: Arc<ResourceRegistry>,
}

impl BlobStore {
    pub fn new(
        root: impl AsRef<Path>,
        resources: Arc<ResourceRegistry>,
    ) -> Result<Self, ImageError> {
        let upload_root = root.as_ref().join("blob-uploads");
        fs::create_dir_all(&upload_root).map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        Ok(Self {
            upload_root,
            sessions: Mutex::new(HashMap::new()),
            resources,
        })
    }

    pub fn begin(&self, params: BlobBeginParams, now_ms: u64) -> Result<BlobSessionId, ImageError> {
        let session_id = BlobSessionId::from(uuid::Uuid::new_v4().to_string());
        let path = self
            .upload_root
            .join(format!("{}.part", uuid::Uuid::new_v4()));
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        self.sessions
            .lock()
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?
            .insert(
                session_id.clone(),
                BlobSession {
                    path,
                    mime: params.mime,
                    declared_length: params.byte_length,
                    written: 0,
                    next_sequence: 0,
                    last_touched_ms: now_ms,
                },
            );
        Ok(session_id)
    }

    pub fn append(&self, params: BlobAppendParams, now_ms: u64) -> Result<u64, ImageError> {
        let decoded = STANDARD
            .decode(params.base64.as_bytes())
            .map_err(|_| blob_error("IMAGE_BLOB_CHUNK_INVALID"))?;
        if decoded.len() > MAX_CHUNK_BYTES {
            return Err(blob_error("IMAGE_BLOB_CHUNK_TOO_LARGE"));
        }
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        let stale = sessions
            .get(&params.session_id)
            .is_some_and(|session| now_ms.saturating_sub(session.last_touched_ms) > SESSION_TTL_MS);
        if stale {
            if let Some(session) = sessions.remove(&params.session_id) {
                let _ = fs::remove_file(session.path);
            }
            return Err(blob_error("IMAGE_BLOB_STALE"));
        }
        let session = sessions
            .get_mut(&params.session_id)
            .ok_or_else(|| blob_error("IMAGE_BLOB_NOT_FOUND"))?;
        if params.sequence != session.next_sequence {
            return Err(blob_error("IMAGE_BLOB_SEQUENCE_INVALID"));
        }
        if session.written.saturating_add(decoded.len() as u64) > session.declared_length {
            return Err(blob_error("IMAGE_BLOB_LENGTH_MISMATCH"));
        }
        let mut file = OpenOptions::new()
            .append(true)
            .open(&session.path)
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        file.write_all(&decoded)
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        session.written += decoded.len() as u64;
        session.next_sequence = session.next_sequence.saturating_add(1);
        session.last_touched_ms = now_ms;
        Ok(session.written)
    }

    pub fn finish(
        &self,
        params: BlobFinishParams,
        now_ms: u64,
    ) -> Result<PublicResource, ImageError> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?
            .remove(&params.session_id)
            .ok_or_else(|| blob_error("IMAGE_BLOB_NOT_FOUND"))?;
        if now_ms.saturating_sub(session.last_touched_ms) > SESSION_TTL_MS {
            let _ = fs::remove_file(session.path);
            return Err(blob_error("IMAGE_BLOB_STALE"));
        }
        self.finish_session(session, params.byte_length, &params.sha256, now_ms)
    }

    pub fn cancel(&self, session_id: &BlobSessionId) -> Result<(), ImageError> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?
            .remove(session_id)
            .ok_or_else(|| blob_error("IMAGE_BLOB_NOT_FOUND"))?;
        fs::remove_file(session.path).map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        Ok(())
    }

    pub(crate) fn has_active(&self) -> Result<bool, ImageError> {
        Ok(!self
            .sessions
            .lock()
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?
            .is_empty())
    }

    pub fn shutdown(&self) -> Result<(), ImageError> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
        let mut failed = false;
        for (_, session) in sessions.drain() {
            failed |= fs::remove_file(session.path).is_err();
        }
        if failed {
            return Err(blob_error("IMAGE_BLOB_IO_FAILED"));
        }
        Ok(())
    }

    fn finish_session(
        &self,
        session: BlobSession,
        declared_finish_length: u64,
        expected_sha256: &str,
        now_ms: u64,
    ) -> Result<PublicResource, ImageError> {
        let cleanup_path = session.path.clone();
        let result = (|| {
            if session.written != session.declared_length
                || declared_finish_length != session.declared_length
            {
                return Err(blob_error("IMAGE_BLOB_LENGTH_MISMATCH"));
            }
            let bytes = fs::read(&session.path).map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
            if hex::encode(Sha256::digest(&bytes)) != expected_sha256 {
                return Err(blob_error("IMAGE_BLOB_CHECKSUM_MISMATCH"));
            }
            let (width, height) = validate_image(&bytes, session.mime)?;
            let destination = self.resources.resource_root().join(format!(
                "{}.{}",
                uuid::Uuid::new_v4(),
                session.mime.extension()
            ));
            fs::rename(&session.path, &destination)
                .map_err(|_| blob_error("IMAGE_BLOB_IO_FAILED"))?;
            self.resources.register_with_dimensions(
                &destination,
                session.mime,
                width,
                height,
                now_ms,
                RESOURCE_TTL,
            )
        })();
        if result.is_err() {
            let _ = fs::remove_file(cleanup_path);
        }
        result
    }
}

fn validate_image(bytes: &[u8], mime: ImageMime) -> Result<(u32, u32), ImageError> {
    let signature_matches = match mime {
        ImageMime::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        ImageMime::Jpeg => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        ImageMime::Webp => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
    };
    if !signature_matches {
        return Err(blob_error("IMAGE_BLOB_CONTENT_INVALID"));
    }
    let expected_format = match mime {
        ImageMime::Png => ImageFormat::Png,
        ImageMime::Jpeg => ImageFormat::Jpeg,
        ImageMime::Webp => ImageFormat::WebP,
    };
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| blob_error("IMAGE_BLOB_CONTENT_INVALID"))?;
    if reader.format() != Some(expected_format) {
        return Err(blob_error("IMAGE_BLOB_CONTENT_INVALID"));
    }
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| blob_error("IMAGE_BLOB_CONTENT_INVALID"))?;
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(blob_error("IMAGE_BLOB_DIMENSIONS_INVALID"));
    }
    Ok((width, height))
}

fn blob_error(code: &'static str) -> ImageError {
    ImageError::new(code, "Image blob operation failed")
}
