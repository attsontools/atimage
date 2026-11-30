use std::fs::File;
use std::io::{BufReader, Read, Write};

use exif::{In, Reader};
use serde::Serialize;

use super::{load_image, processing_error, public_stem, publish_atomic};
use crate::protocol::{InputOutputParams, InputTokenParams};
use crate::selections::SelectionResolver;
use crate::ImageError;

#[derive(Debug, Serialize)]
pub struct ExifField {
    pub tag: String,
    pub value: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StripExifResponse {
    pub output_name: String,
}

pub fn read(
    selections: &dyn SelectionResolver,
    params: InputTokenParams,
) -> Result<Vec<ExifField>, ImageError> {
    let selected = selections.consume_file(&params.input_token)?;
    load_image(&selected.path)?;
    let file = File::open(&selected.path).map_err(|_| processing_error())?;
    let mut reader = BufReader::new(file);
    let exif = match Reader::new().read_from_container(&mut reader) {
        Ok(exif) => exif,
        Err(exif::Error::NotFound(_)) => return Ok(Vec::new()),
        Err(_) => return Err(exif_error()),
    };
    Ok(exif
        .fields()
        .filter(|field| matches!(field.ifd_num, In::PRIMARY | In::THUMBNAIL))
        .take(256)
        .map(|field| ExifField {
            tag: field.tag.to_string().chars().take(128).collect(),
            value: field
                .display_value()
                .to_string()
                .chars()
                .take(2048)
                .collect(),
        })
        .collect())
}

pub fn strip(
    selections: &dyn SelectionResolver,
    params: InputOutputParams,
) -> Result<StripExifResponse, ImageError> {
    let selected = selections.consume_file(&params.input_token)?;
    let output = selections.consume_directory(&params.output_token)?;
    let loaded = load_image(&selected.path)?;
    if loaded.format != image::ImageFormat::Jpeg {
        return Err(ImageError::new(
            "IMAGE_EXIF_UNSUPPORTED",
            "EXIF stripping supports JPEG images only",
        ));
    }
    let mut input = Vec::new();
    File::open(&selected.path)
        .and_then(|mut file| file.read_to_end(&mut input))
        .map_err(|_| exif_error())?;
    let cleaned = remove_jpeg_exif(&input)?;
    let stem = public_stem(&selected.name);
    let (_, output_name, _) = publish_atomic(
        &output.path,
        |index| {
            if index == 0 {
                format!("{stem}_no_exif.jpg")
            } else {
                format!("{stem}_no_exif_{index}.jpg")
            }
        },
        |file| file.write_all(&cleaned).map_err(|_| exif_error()),
    )?;
    Ok(StripExifResponse { output_name })
}

fn remove_jpeg_exif(input: &[u8]) -> Result<Vec<u8>, ImageError> {
    if input.len() < 2 || input[..2] != [0xff, 0xd8] {
        return Err(exif_error());
    }
    let mut output = Vec::with_capacity(input.len());
    output.extend_from_slice(&input[..2]);
    let mut index = 2;
    while index + 1 < input.len() {
        if input[index] != 0xff {
            output.extend_from_slice(&input[index..]);
            break;
        }
        let marker = input[index + 1];
        if matches!(marker, 0xd0..=0xd9) || marker == 0x01 {
            output.extend_from_slice(&input[index..index + 2]);
            index += 2;
            continue;
        }
        if index + 3 >= input.len() {
            return Err(exif_error());
        }
        let length = usize::from(u16::from_be_bytes([input[index + 2], input[index + 3]]));
        if length < 2 || index + 2 + length > input.len() {
            return Err(exif_error());
        }
        let is_exif = marker == 0xe1
            && index + 10 <= input.len()
            && &input[index + 4..index + 10] == b"Exif\0\0";
        if !is_exif {
            output.extend_from_slice(&input[index..index + 2 + length]);
        }
        index += 2 + length;
        if marker == 0xda {
            output.extend_from_slice(&input[index..]);
            break;
        }
    }
    Ok(output)
}

fn exif_error() -> ImageError {
    ImageError::new("IMAGE_EXIF_FAILED", "Unable to process image metadata")
}
