pub mod capture;
pub mod clipboard;
pub mod compress;
pub mod convert;
pub mod exif;
pub mod ocr;
pub mod packaged_runtime;
pub mod windows;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{DynamicImage, ImageFormat, ImageReader};

use serde::Serialize;

use crate::atomic;
use crate::models::{ImageMime, PublicResource};
use crate::protocol::{
    BatchProcessParams, ConvertParams, InputOutputParams, InputTokenParams, OcrParams,
    ResourceOutputParams,
};
use crate::resources::ResourceRegistry;
use crate::selections::SelectionResolver;
use crate::ImageError;

const MAX_INPUT_BYTES: u64 = 50 * 1024 * 1024;
const MAX_DIMENSION: u32 = 32_768;
const MAX_PIXELS: u64 = 100_000_000;

pub struct ImageProcessor {
    selections: Arc<dyn SelectionResolver>,
    resources: Arc<ResourceRegistry>,
    ocr: Option<ocr::OcrEngine>,
}

impl ImageProcessor {
    pub fn new(selections: Arc<dyn SelectionResolver>, resources: Arc<ResourceRegistry>) -> Self {
        Self {
            selections,
            resources,
            ocr: None,
        }
    }

    pub fn with_ocr(
        selections: Arc<dyn SelectionResolver>,
        resources: Arc<ResourceRegistry>,
        ocr: ocr::OcrEngine,
    ) -> Self {
        Self {
            selections,
            resources,
            ocr: Some(ocr),
        }
    }

    pub fn ocr_available(&self) -> bool {
        self.ocr.is_some()
    }

    pub fn compress(
        &self,
        params: BatchProcessParams,
    ) -> Result<compress::CompressResponse, ImageError> {
        compress::compress_batch(self.selections.as_ref(), params)
    }

    pub fn convert(&self, params: ConvertParams) -> Result<convert::ConvertResponse, ImageError> {
        convert::convert_batch(self.selections.as_ref(), params)
    }

    pub fn read_exif(&self, params: InputTokenParams) -> Result<Vec<exif::ExifField>, ImageError> {
        exif::read(self.selections.as_ref(), params)
    }

    pub fn strip_exif(
        &self,
        params: InputOutputParams,
    ) -> Result<exif::StripExifResponse, ImageError> {
        exif::strip(self.selections.as_ref(), params)
    }

    pub fn run_ocr(&self, params: OcrParams) -> Result<ocr::OcrResponse, ImageError> {
        let engine = self.ocr.as_ref().ok_or_else(|| {
            ImageError::new("IMAGE_OCR_UNAVAILABLE", "Image OCR runtime is unavailable")
        })?;
        engine.validate_languages(&params.languages)?;
        let selected = self.selections.consume_file(&params.input_token)?;
        load_image(&selected.path)?;
        Ok(ocr::OcrResponse {
            text: engine.recognize(&selected.path, &params.languages)?,
        })
    }

    pub fn run_ocr_resource(
        &self,
        resource_id: &crate::models::ResourceId,
        languages: &str,
        now_ms: u64,
    ) -> Result<ocr::OcrResponse, ImageError> {
        let engine = self.ocr.as_ref().ok_or_else(|| {
            ImageError::new("IMAGE_OCR_UNAVAILABLE", "Image OCR runtime is unavailable")
        })?;
        engine.validate_languages(languages)?;
        let descriptor = self.resources.resolve_current(resource_id, now_ms)?;
        load_image(&descriptor.path)?;
        Ok(ocr::OcrResponse {
            text: engine.recognize(&descriptor.path, languages)?,
        })
    }

    pub fn preview(
        &self,
        params: InputTokenParams,
        now_ms: u64,
    ) -> Result<PreviewResponse, ImageError> {
        let selected = self.selections.consume_file(&params.input_token)?;
        let loaded = load_image(&selected.path)?;
        let mime = image_mime(loaded.format)?;
        let destination = self.resources.resource_root().join(format!(
            "{}.{}",
            uuid::Uuid::new_v4(),
            mime.extension()
        ));
        fs::copy(&selected.path, &destination).map_err(|_| output_error())?;
        let resource = self.resources.register_with_dimensions(
            &destination,
            mime,
            loaded.width,
            loaded.height,
            now_ms,
            std::time::Duration::from_secs(60 * 60),
        );
        match resource {
            Ok(resource) => Ok(PreviewResponse {
                name: safe_public_name(&selected.name),
                resource,
            }),
            Err(error) => {
                let _ = fs::remove_file(destination);
                Err(error)
            }
        }
    }

    pub fn write_output(
        &self,
        params: ResourceOutputParams,
        now_ms: u64,
    ) -> Result<OutputWriteResponse, ImageError> {
        let target = self.selections.consume_save_target(&params.output_token)?;
        let descriptor = self
            .resources
            .resolve_current(&params.resource_id, now_ms)?;
        let parent = target.path.parent().ok_or_else(selection_error)?;
        if !parent.is_dir() {
            return Err(selection_error());
        }
        let temporary = parent.join(format!(".atimage-{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| {
            fs::copy(&descriptor.path, &temporary).map_err(|_| output_error())?;
            let file = fs::OpenOptions::new()
                .write(true)
                .open(&temporary)
                .map_err(|_| output_error())?;
            file.sync_all().map_err(|_| output_error())?;
            atomic::replace(&temporary, &target.path).map_err(|_| output_error())?;
            Ok(OutputWriteResponse {
                name: safe_public_name(&target.name),
                byte_length: descriptor.byte_length,
            })
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewResponse {
    pub name: String,
    #[serde(flatten)]
    pub resource: PublicResource,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputWriteResponse {
    pub name: String,
    pub byte_length: u64,
}

struct LoadedImage {
    image: DynamicImage,
    format: ImageFormat,
    original_size: u64,
    width: u32,
    height: u32,
}

fn load_image(path: &Path) -> Result<LoadedImage, ImageError> {
    let metadata = fs::metadata(path).map_err(|_| processing_error())?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_INPUT_BYTES {
        return Err(processing_error());
    }
    let reader = ImageReader::open(path)
        .map_err(|_| processing_error())?
        .with_guessed_format()
        .map_err(|_| processing_error())?;
    let format = reader.format().ok_or_else(processing_error)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err(processing_error());
    }
    let (width, height) = reader.into_dimensions().map_err(|_| processing_error())?;
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(ImageError::new(
            "IMAGE_DIMENSIONS_INVALID",
            "Image dimensions exceed the processing limit",
        ));
    }
    let image = ImageReader::open(path)
        .map_err(|_| processing_error())?
        .with_guessed_format()
        .map_err(|_| processing_error())?
        .decode()
        .map_err(|_| processing_error())?;
    Ok(LoadedImage {
        image,
        format,
        original_size: metadata.len(),
        width,
        height,
    })
}

fn public_stem(name: &str) -> String {
    let file_name = public_basename(name);
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("image");
    let cleaned = stem
        .chars()
        .filter(|character| !character.is_control() && !matches!(character, '/' | '\\' | ':'))
        .take(120)
        .collect::<String>();
    if cleaned.is_empty() {
        "image".into()
    } else {
        cleaned
    }
}

pub(super) fn safe_public_name(name: &str) -> String {
    public_basename(name)
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect()
}

fn public_basename(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or("image")
}

fn image_mime(format: ImageFormat) -> Result<ImageMime, ImageError> {
    match format {
        ImageFormat::Png => Ok(ImageMime::Png),
        ImageFormat::Jpeg => Ok(ImageMime::Jpeg),
        ImageFormat::WebP => Ok(ImageMime::Webp),
        _ => Err(processing_error()),
    }
}

fn publish_atomic<F>(
    output_directory: &Path,
    name_for_index: impl Fn(usize) -> String,
    write: F,
) -> Result<(PathBuf, String, u64), ImageError>
where
    F: FnOnce(&mut fs::File) -> Result<(), ImageError>,
{
    if !output_directory.is_dir() {
        return Err(selection_error());
    }
    let temporary = output_directory.join(format!(".atimage-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&temporary)
            .map_err(|_| output_error())?;
        write(&mut file)?;
        file.sync_all().map_err(|_| output_error())?;
        drop(file);

        for index in 0..10_000 {
            let name = name_for_index(index);
            let destination = output_directory.join(&name);
            match fs::hard_link(&temporary, &destination) {
                Ok(()) => {
                    let size = fs::metadata(&destination)
                        .map_err(|_| output_error())?
                        .len();
                    return Ok((destination, name, size));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(output_error()),
            }
        }
        Err(output_error())
    })();
    let _ = fs::remove_file(&temporary);
    result
}

fn processing_error() -> ImageError {
    ImageError::new(
        "IMAGE_PROCESSING_FAILED",
        "Unable to process selected image",
    )
}

fn selection_error() -> ImageError {
    ImageError::new(
        "IMAGE_SELECTION_INVALID",
        "Image selection is invalid or consumed",
    )
}

fn output_error() -> ImageError {
    ImageError::new("IMAGE_OUTPUT_FAILED", "Unable to write image output")
}
