use std::path::PathBuf;

use crate::models::{ResourceId, ResourceMime};
use crate::resources::ResourceRegistry;
use crate::ImageError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewMethod {
    Get,
    Head,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewBody {
    pub path: PathBuf,
    pub offset: u64,
    pub length: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub content_length: u64,
    pub content_range: Option<String>,
    pub body: Option<PreviewBody>,
}

pub fn parse_byte_range(value: &str, file_size: u64) -> Result<ByteRange, ()> {
    if file_size == 0 {
        return Err(());
    }
    let range = value.trim().strip_prefix("bytes=").ok_or(())?;
    if range.is_empty() || range.contains(',') {
        return Err(());
    }
    let (start, end) = range.split_once('-').ok_or(())?;
    match (start.trim(), end.trim()) {
        ("", "") => Err(()),
        ("", suffix) => {
            let suffix = suffix.parse::<u64>().map_err(|_| ())?;
            if suffix == 0 {
                return Err(());
            }
            Ok(ByteRange {
                start: file_size.saturating_sub(suffix),
                end: file_size - 1,
            })
        }
        (start, "") => {
            let start = start.parse::<u64>().map_err(|_| ())?;
            if start >= file_size {
                return Err(());
            }
            Ok(ByteRange {
                start,
                end: file_size - 1,
            })
        }
        (start, end) => {
            let start = start.parse::<u64>().map_err(|_| ())?;
            let end = end.parse::<u64>().map_err(|_| ())?.min(file_size - 1);
            if start >= file_size || end < start {
                return Err(());
            }
            Ok(ByteRange { start, end })
        }
    }
}

pub fn prepare_response(
    resources: &ResourceRegistry,
    resource_id: &ResourceId,
    method: PreviewMethod,
    range_header: Option<&str>,
    now_ms: u64,
) -> Result<PreviewResponse, ImageError> {
    let descriptor = resources.resolve_current(resource_id, now_ms)?;
    let content_type = match descriptor.mime {
        ResourceMime::Webm => "video/webm",
        ResourceMime::Mp4 => "video/mp4",
        _ => {
            return Err(ImageError::new(
                "IMAGE_RECORDING_RESOURCE_INVALID",
                "Recording resource is invalid",
            ))
        }
    };
    let range = match range_header {
        Some(value) => match parse_byte_range(value, descriptor.byte_length) {
            Ok(range) => Some(range),
            Err(()) => {
                return Ok(PreviewResponse {
                    status: 416,
                    content_type,
                    content_length: 0,
                    content_range: Some(format!("bytes */{}", descriptor.byte_length)),
                    body: None,
                })
            }
        },
        None => None,
    };
    let (status, offset, length, content_range) = match range {
        Some(range) => (
            206,
            range.start,
            range.end - range.start + 1,
            Some(format!(
                "bytes {}-{}/{}",
                range.start, range.end, descriptor.byte_length
            )),
        ),
        None => (200, 0, descriptor.byte_length, None),
    };
    let body = if method == PreviewMethod::Get && length > 0 {
        Some(PreviewBody {
            path: descriptor.path,
            offset,
            length,
        })
    } else {
        None
    };
    Ok(PreviewResponse {
        status,
        content_type,
        content_length: length,
        content_range,
        body,
    })
}
