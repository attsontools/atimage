use std::io::{Seek, SeekFrom};

use image::codecs::jpeg::JpegEncoder;
use image::ImageFormat;
use serde::Serialize;

use super::{load_image, processing_error, public_stem, publish_atomic, safe_public_name};
use crate::protocol::BatchProcessParams;
use crate::selections::SelectionResolver;
use crate::ImageError;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressItemResult {
    pub input_token: String,
    pub input_name: String,
    pub output_name: String,
    pub original_size: u64,
    pub compressed_size: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressFailure {
    pub input_token: String,
    pub input_name: String,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct CompressResponse {
    pub succeeded: Vec<CompressItemResult>,
    pub failed: Vec<CompressFailure>,
}

pub fn compress_batch(
    selections: &dyn SelectionResolver,
    params: BatchProcessParams,
) -> Result<CompressResponse, ImageError> {
    let output = selections.consume_directory(&params.output_token)?;
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    for token in params.input_tokens {
        let selected = match selections.consume_file(&token) {
            Ok(selected) => selected,
            Err(error) => {
                failed.push(failure(token, "Selected image", error));
                continue;
            }
        };
        match compress_one(&selected.path, &selected.name, &output.path, params.quality) {
            Ok((output_name, original_size, compressed_size)) => {
                succeeded.push(CompressItemResult {
                    input_token: token,
                    input_name: safe_public_name(&selected.name),
                    output_name,
                    original_size,
                    compressed_size,
                });
            }
            Err(error) => failed.push(failure(token, &selected.name, error)),
        }
    }
    Ok(CompressResponse { succeeded, failed })
}

fn compress_one(
    input: &std::path::Path,
    input_name: &str,
    output_directory: &std::path::Path,
    quality: u8,
) -> Result<(String, u64, u64), ImageError> {
    let loaded = load_image(input)?;
    let (extension, suffix) = match loaded.format {
        ImageFormat::Jpeg => ("jpg", "_compressed"),
        ImageFormat::Png => ("png", "_compressed"),
        ImageFormat::WebP => ("webp", "_compressed"),
        _ => return Err(processing_error()),
    };
    let stem = public_stem(input_name);
    let (_, output_name, compressed_size) = publish_atomic(
        output_directory,
        |index| {
            if index == 0 {
                format!("{stem}{suffix}.{extension}")
            } else {
                format!("{stem}{suffix}_{index}.{extension}")
            }
        },
        |file| {
            file.seek(SeekFrom::Start(0))
                .map_err(|_| processing_error())?;
            if loaded.format == ImageFormat::Jpeg {
                JpegEncoder::new_with_quality(file, quality)
                    .encode_image(&loaded.image.to_rgb8())
                    .map_err(|_| processing_error())
            } else {
                loaded
                    .image
                    .write_to(file, loaded.format)
                    .map_err(|_| processing_error())
            }
        },
    )?;
    Ok((output_name, loaded.original_size, compressed_size))
}

fn failure(token: String, name: &str, error: ImageError) -> CompressFailure {
    CompressFailure {
        input_token: token,
        input_name: safe_public_name(name),
        message: error.message,
    }
}
