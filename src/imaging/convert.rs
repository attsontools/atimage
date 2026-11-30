use image::codecs::jpeg::JpegEncoder;
use image::ImageFormat;
use serde::Serialize;

use super::compress::CompressFailure;
use super::{load_image, processing_error, public_stem, publish_atomic, safe_public_name};
use crate::protocol::{ConvertParams, TargetFormat};
use crate::selections::SelectionResolver;
use crate::ImageError;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertItemResult {
    pub input_token: String,
    pub input_name: String,
    pub output_name: String,
    pub original_size: u64,
    pub converted_size: u64,
}

#[derive(Debug, Serialize)]
pub struct ConvertResponse {
    pub succeeded: Vec<ConvertItemResult>,
    pub failed: Vec<CompressFailure>,
}

pub fn convert_batch(
    selections: &dyn SelectionResolver,
    params: ConvertParams,
) -> Result<ConvertResponse, ImageError> {
    let output = selections.consume_directory(&params.output_token)?;
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    for token in params.input_tokens {
        let selected = match selections.consume_file(&token) {
            Ok(selected) => selected,
            Err(error) => {
                failed.push(CompressFailure {
                    input_token: token,
                    input_name: "Selected image".into(),
                    message: error.message,
                });
                continue;
            }
        };
        match convert_one(
            &selected.path,
            &selected.name,
            &output.path,
            params.target_format,
            params.quality,
        ) {
            Ok((output_name, original_size, converted_size)) => {
                succeeded.push(ConvertItemResult {
                    input_token: token,
                    input_name: safe_public_name(&selected.name),
                    output_name,
                    original_size,
                    converted_size,
                });
            }
            Err(error) => failed.push(CompressFailure {
                input_token: token,
                input_name: safe_public_name(&selected.name),
                message: error.message,
            }),
        }
    }
    Ok(ConvertResponse { succeeded, failed })
}

fn convert_one(
    input: &std::path::Path,
    input_name: &str,
    output_directory: &std::path::Path,
    target: TargetFormat,
    quality: u8,
) -> Result<(String, u64, u64), ImageError> {
    let loaded = load_image(input)?;
    let (format, extension) = match target {
        TargetFormat::Jpg => (ImageFormat::Jpeg, "jpg"),
        TargetFormat::Png => (ImageFormat::Png, "png"),
        TargetFormat::Webp => (ImageFormat::WebP, "webp"),
    };
    let stem = public_stem(input_name);
    let (_, output_name, converted_size) = publish_atomic(
        output_directory,
        |index| {
            if index == 0 {
                format!("{stem}.{extension}")
            } else {
                format!("{stem}_{index}.{extension}")
            }
        },
        |file| {
            if format == ImageFormat::Jpeg {
                JpegEncoder::new_with_quality(file, quality)
                    .encode_image(&loaded.image.to_rgb8())
                    .map_err(|_| processing_error())
            } else {
                loaded
                    .image
                    .write_to(file, format)
                    .map_err(|_| processing_error())
            }
        },
    )?;
    Ok((output_name, loaded.original_size, converted_size))
}
