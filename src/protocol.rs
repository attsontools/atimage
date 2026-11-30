use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use crate::models::{BlobSessionId, ImageMime, ResourceId};
use crate::ImageError;

pub const IMAGE_METHODS: [&str; 34] = [
    "image.compress",
    "image.convert",
    "image.exif.read",
    "image.exif.strip",
    "image.ocr.run",
    "image.file.preview",
    "image.output.write",
    "image.blob.begin",
    "image.blob.append",
    "image.blob.finish",
    "image.blob.cancel",
    "image.capture.capabilities",
    "image.capture.prepare",
    "image.capture.commit",
    "image.capture.ocr",
    "image.capture.pin",
    "image.clipboard.copy",
    "image.capture.shortcut.get",
    "image.capture.shortcut.set",
    "image.recording.shortcut.get",
    "image.recording.shortcut.set",
    "image.recording.capabilities",
    "image.recording.prepare",
    "image.recording.start",
    "image.recording.pause",
    "image.recording.resume",
    "image.recording.stop",
    "image.recording.cancel",
    "image.recording.file.begin",
    "image.recording.file.append",
    "image.recording.file.finish",
    "image.recording.file.cancel",
    "image.recording.save",
    "image.recording.discard",
];

const MAX_ENVELOPE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOKEN_CHARS: usize = 256;
const MAX_ID_CHARS: usize = 128;
const MAX_BATCH: usize = 64;
const MAX_BLOB_BYTES: u64 = 50 * 1024 * 1024;
const MAX_BASE64_CHARS: usize = MAX_ENVELOPE_BYTES;
const MAX_DIMENSION: u32 = 32_768;
const MAX_PIXELS: u64 = 100_000_000;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EmptyParams {}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchProcessParams {
    pub input_tokens: Vec<String>,
    pub output_token: String,
    pub quality: u8,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TargetFormat {
    Jpg,
    Png,
    Webp,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConvertParams {
    pub input_tokens: Vec<String>,
    pub output_token: String,
    pub target_format: TargetFormat,
    pub quality: u8,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputTokenParams {
    pub input_token: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputOutputParams {
    pub input_token: String,
    pub output_token: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OcrParams {
    pub input_token: String,
    pub languages: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceParams {
    pub resource_id: ResourceId,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceOutputParams {
    pub resource_id: ResourceId,
    pub output_token: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlobBeginParams {
    pub mime: ImageMime,
    pub byte_length: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlobAppendParams {
    pub session_id: BlobSessionId,
    pub sequence: u32,
    pub base64: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlobFinishParams {
    pub session_id: BlobSessionId,
    pub byte_length: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlobSessionParams {
    pub session_id: BlobSessionId,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    Screenshot,
    Recording,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapturePrepareParams {
    pub mode: CaptureMode,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShortcutSetParams {
    pub shortcut: String,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RecordingSource {
    Region,
    Window,
    Fullscreen,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingOptions {
    pub resolution: String,
    pub frame_rate: u32,
    pub system_audio: bool,
    pub microphone: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordingPrepareParams {
    pub source: RecordingSource,
    pub options: RecordingOptions,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingStartParams {
    pub session_id: String,
    pub region: Region,
    pub resolution: String,
    pub frame_rate: u32,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingSessionParams {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum RecordingExtension {
    #[serde(rename = "webm")]
    Webm,
    #[serde(rename = "mp4")]
    Mp4,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingFileBeginParams {
    pub mime: String,
    pub extension: RecordingExtension,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingFileAppendParams {
    pub session_id: String,
    pub sequence: u32,
    pub base64: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordingFileFinishParams {
    pub session_id: String,
    pub extension: RecordingExtension,
    pub byte_length: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageRequest {
    Compress(BatchProcessParams),
    Convert(ConvertParams),
    ExifRead(InputTokenParams),
    ExifStrip(InputOutputParams),
    OcrRun(OcrParams),
    FilePreview(InputTokenParams),
    OutputWrite(ResourceOutputParams),
    BlobBegin(BlobBeginParams),
    BlobAppend(BlobAppendParams),
    BlobFinish(BlobFinishParams),
    BlobCancel(BlobSessionParams),
    CaptureCapabilities(EmptyParams),
    CapturePrepare(CapturePrepareParams),
    CaptureCommit(ResourceParams),
    CaptureOcr(ResourceParams),
    CapturePin(ResourceParams),
    ClipboardCopy(ResourceParams),
    CaptureShortcutGet(EmptyParams),
    CaptureShortcutSet(ShortcutSetParams),
    RecordingShortcutGet(EmptyParams),
    RecordingShortcutSet(ShortcutSetParams),
    RecordingCapabilities(EmptyParams),
    RecordingPrepare(RecordingPrepareParams),
    RecordingStart(RecordingStartParams),
    RecordingPause(RecordingSessionParams),
    RecordingResume(RecordingSessionParams),
    RecordingStop(RecordingSessionParams),
    RecordingCancel(RecordingSessionParams),
    RecordingFileBegin(RecordingFileBeginParams),
    RecordingFileAppend(RecordingFileAppendParams),
    RecordingFileFinish(RecordingFileFinishParams),
    RecordingFileCancel(RecordingSessionParams),
    RecordingSave(ResourceOutputParams),
    RecordingDiscard(ResourceParams),
}

pub fn parse_request(method: &str, params: Value) -> Result<ImageRequest, ImageError> {
    let envelope_size = method.len()
        + serde_json::to_vec(&params)
            .map_err(|_| invalid_params())?
            .len();
    if envelope_size > MAX_ENVELOPE_BYTES {
        return Err(ImageError::new(
            "IMAGE_REQUEST_TOO_LARGE",
            "Image request exceeds the message limit",
        ));
    }

    let request = match method {
        "image.compress" => ImageRequest::Compress(decode(params)?),
        "image.convert" => ImageRequest::Convert(decode(params)?),
        "image.exif.read" => ImageRequest::ExifRead(decode(params)?),
        "image.exif.strip" => ImageRequest::ExifStrip(decode(params)?),
        "image.ocr.run" => ImageRequest::OcrRun(decode(params)?),
        "image.file.preview" => ImageRequest::FilePreview(decode(params)?),
        "image.output.write" => ImageRequest::OutputWrite(decode(params)?),
        "image.blob.begin" => ImageRequest::BlobBegin(decode(params)?),
        "image.blob.append" => ImageRequest::BlobAppend(decode(params)?),
        "image.blob.finish" => ImageRequest::BlobFinish(decode(params)?),
        "image.blob.cancel" => ImageRequest::BlobCancel(decode(params)?),
        "image.capture.capabilities" => ImageRequest::CaptureCapabilities(decode(params)?),
        "image.capture.prepare" => ImageRequest::CapturePrepare(decode(params)?),
        "image.capture.commit" => ImageRequest::CaptureCommit(decode(params)?),
        "image.capture.ocr" => ImageRequest::CaptureOcr(decode(params)?),
        "image.capture.pin" => ImageRequest::CapturePin(decode(params)?),
        "image.clipboard.copy" => ImageRequest::ClipboardCopy(decode(params)?),
        "image.capture.shortcut.get" => ImageRequest::CaptureShortcutGet(decode(params)?),
        "image.capture.shortcut.set" => ImageRequest::CaptureShortcutSet(decode(params)?),
        "image.recording.shortcut.get" => ImageRequest::RecordingShortcutGet(decode(params)?),
        "image.recording.shortcut.set" => ImageRequest::RecordingShortcutSet(decode(params)?),
        "image.recording.capabilities" => ImageRequest::RecordingCapabilities(decode(params)?),
        "image.recording.prepare" => ImageRequest::RecordingPrepare(decode(params)?),
        "image.recording.start" => ImageRequest::RecordingStart(decode(params)?),
        "image.recording.pause" => ImageRequest::RecordingPause(decode(params)?),
        "image.recording.resume" => ImageRequest::RecordingResume(decode(params)?),
        "image.recording.stop" => ImageRequest::RecordingStop(decode(params)?),
        "image.recording.cancel" => ImageRequest::RecordingCancel(decode(params)?),
        "image.recording.file.begin" => ImageRequest::RecordingFileBegin(decode(params)?),
        "image.recording.file.append" => ImageRequest::RecordingFileAppend(decode(params)?),
        "image.recording.file.finish" => ImageRequest::RecordingFileFinish(decode(params)?),
        "image.recording.file.cancel" => ImageRequest::RecordingFileCancel(decode(params)?),
        "image.recording.save" => ImageRequest::RecordingSave(decode(params)?),
        "image.recording.discard" => ImageRequest::RecordingDiscard(decode(params)?),
        _ => {
            return Err(ImageError::new(
                "NATIVE_SERVICE_METHOD_NOT_FOUND",
                "Image service method not found",
            ))
        }
    };
    validate(&request)?;
    Ok(request)
}

fn decode<T: DeserializeOwned>(params: Value) -> Result<T, ImageError> {
    serde_json::from_value(params).map_err(|_| invalid_params())
}

fn validate(request: &ImageRequest) -> Result<(), ImageError> {
    match request {
        ImageRequest::Compress(params) => {
            validate_batch(&params.input_tokens)?;
            validate_token(&params.output_token)?;
            validate_quality(params.quality)
        }
        ImageRequest::Convert(params) => {
            validate_batch(&params.input_tokens)?;
            validate_token(&params.output_token)?;
            validate_quality(params.quality)
        }
        ImageRequest::ExifRead(params) | ImageRequest::FilePreview(params) => {
            validate_token(&params.input_token)
        }
        ImageRequest::ExifStrip(params) => {
            validate_token(&params.input_token)?;
            validate_token(&params.output_token)
        }
        ImageRequest::OcrRun(params) => {
            validate_token(&params.input_token)?;
            validate_text(&params.languages, 64)
        }
        ImageRequest::OutputWrite(params) | ImageRequest::RecordingSave(params) => {
            validate_id(params.resource_id.as_str())?;
            validate_token(&params.output_token)
        }
        ImageRequest::BlobBegin(params) => {
            if params.byte_length == 0 || params.byte_length > MAX_BLOB_BYTES {
                return Err(invalid_params());
            }
            Ok(())
        }
        ImageRequest::BlobAppend(params) => {
            validate_id(params.session_id.as_str())?;
            validate_text(&params.base64, MAX_BASE64_CHARS)
        }
        ImageRequest::BlobFinish(params) => {
            validate_id(params.session_id.as_str())?;
            if params.byte_length == 0 || params.byte_length > MAX_BLOB_BYTES {
                return Err(invalid_params());
            }
            if params.sha256.len() != 64
                || !params
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err(invalid_params());
            }
            Ok(())
        }
        ImageRequest::BlobCancel(params) => validate_id(params.session_id.as_str()),
        ImageRequest::CapturePrepare(_) => Ok(()),
        ImageRequest::CaptureCommit(params)
        | ImageRequest::CaptureOcr(params)
        | ImageRequest::CapturePin(params)
        | ImageRequest::ClipboardCopy(params)
        | ImageRequest::RecordingDiscard(params) => validate_id(params.resource_id.as_str()),
        ImageRequest::CaptureShortcutSet(params) | ImageRequest::RecordingShortcutSet(params) => {
            validate_text(&params.shortcut, 128)
        }
        ImageRequest::RecordingPrepare(params) => {
            validate_resolution(&params.options.resolution)?;
            validate_frame_rate(params.options.frame_rate)
        }
        ImageRequest::RecordingStart(params) => {
            validate_id(&params.session_id)?;
            validate_region(&params.region)?;
            validate_resolution(&params.resolution)?;
            validate_frame_rate(params.frame_rate)
        }
        ImageRequest::RecordingPause(params)
        | ImageRequest::RecordingResume(params)
        | ImageRequest::RecordingStop(params)
        | ImageRequest::RecordingCancel(params)
        | ImageRequest::RecordingFileCancel(params) => validate_id(&params.session_id),
        ImageRequest::RecordingFileBegin(params) => {
            validate_text(&params.mime, 128)?;
            let valid = match params.extension {
                RecordingExtension::Webm => recording_mime_matches(&params.mime, "video/webm"),
                RecordingExtension::Mp4 => recording_mime_matches(&params.mime, "video/mp4"),
            };
            if valid {
                Ok(())
            } else {
                Err(invalid_params())
            }
        }
        ImageRequest::RecordingFileAppend(params) => {
            validate_id(&params.session_id)?;
            validate_text(&params.base64, MAX_BASE64_CHARS)
        }
        ImageRequest::RecordingFileFinish(params) => {
            validate_id(&params.session_id)?;
            if params.byte_length == 0 || params.byte_length > 4 * 1024 * 1024 * 1024 {
                return Err(invalid_params());
            }
            if params.sha256.len() != 64
                || !params
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err(invalid_params());
            }
            Ok(())
        }
        ImageRequest::CaptureCapabilities(_)
        | ImageRequest::CaptureShortcutGet(_)
        | ImageRequest::RecordingShortcutGet(_)
        | ImageRequest::RecordingCapabilities(_) => Ok(()),
    }
}

fn validate_batch(tokens: &[String]) -> Result<(), ImageError> {
    if tokens.is_empty() || tokens.len() > MAX_BATCH {
        return Err(invalid_params());
    }
    for token in tokens {
        validate_token(token)?;
    }
    Ok(())
}

fn validate_quality(quality: u8) -> Result<(), ImageError> {
    if (1..=100).contains(&quality) {
        Ok(())
    } else {
        Err(invalid_params())
    }
}

fn validate_token(value: &str) -> Result<(), ImageError> {
    validate_text(value, MAX_TOKEN_CHARS)
}

fn validate_id(value: &str) -> Result<(), ImageError> {
    validate_text(value, MAX_ID_CHARS)
}

fn validate_text(value: &str, max_chars: usize) -> Result<(), ImageError> {
    let count = value.chars().count();
    if count == 0 || count > max_chars || value.chars().any(char::is_control) {
        return Err(invalid_params());
    }
    Ok(())
}

fn validate_region(region: &Region) -> Result<(), ImageError> {
    let pixels = u64::from(region.width) * u64::from(region.height);
    if region.width == 0
        || region.height == 0
        || region.width > MAX_DIMENSION
        || region.height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(invalid_params());
    }
    Ok(())
}

fn validate_resolution(value: &str) -> Result<(), ImageError> {
    if matches!(value, "original" | "1080" | "720") {
        Ok(())
    } else {
        Err(invalid_params())
    }
}

fn validate_frame_rate(value: u32) -> Result<(), ImageError> {
    if (1..=120).contains(&value) {
        Ok(())
    } else {
        Err(invalid_params())
    }
}

pub(crate) fn recording_mime_matches(value: &str, expected: &str) -> bool {
    let mut parts = value.split(';');
    if parts.next() != Some(expected) {
        return false;
    }
    parts.all(|parameter| {
        let parameter = parameter.trim();
        parameter
            .split_once('=')
            .is_some_and(|(name, value)| !name.trim().is_empty() && !value.trim().is_empty())
    })
}

fn invalid_params() -> ImageError {
    ImageError::new("IMAGE_INVALID_PARAMS", "Invalid image request parameters")
}
