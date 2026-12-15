use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::resources::ResourceDescriptor;
use crate::ImageError;

#[derive(Debug, Clone)]
pub struct ClipboardImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl ClipboardImage {
    pub fn encode_png(&self) -> Result<Vec<u8>, ImageError> {
        let image = RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or_else(clipboard_error)?;
        let mut output = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut output, ImageFormat::Png)
            .map_err(|_| clipboard_error())?;
        Ok(output.into_inner())
    }
}

pub trait ClipboardWriter: Send + Sync {
    fn write(&self, image: ClipboardImage) -> Result<(), ImageError>;
}

pub struct UnavailableClipboard;

impl ClipboardWriter for UnavailableClipboard {
    fn write(&self, _image: ClipboardImage) -> Result<(), ImageError> {
        Err(clipboard_error())
    }
}

pub struct SystemClipboardWriter;

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl ClipboardWriter for SystemClipboardWriter {
    fn write(&self, image: ClipboardImage) -> Result<(), ImageError> {
        use std::borrow::Cow;

        let width = usize::try_from(image.width).map_err(|_| clipboard_error())?;
        let height = usize::try_from(image.height).map_err(|_| clipboard_error())?;
        let mut clipboard = arboard::Clipboard::new().map_err(|_| clipboard_error())?;
        clipboard
            .set_image(arboard::ImageData {
                width,
                height,
                bytes: Cow::Owned(image.rgba),
            })
            .map_err(|_| clipboard_error())
    }
}

#[cfg(target_os = "linux")]
impl ClipboardWriter for SystemClipboardWriter {
    fn write(&self, image: ClipboardImage) -> Result<(), ImageError> {
        let result = write_linux_image_with(
            &image,
            std::env::var_os("WAYLAND_DISPLAY").is_some(),
            std::env::var_os("DISPLAY").is_some(),
            write_wayland_image,
            x11::write,
        );
        result.map_err(|_| clipboard_error())
    }
}

#[cfg(target_os = "linux")]
fn write_linux_image_with(
    image: &ClipboardImage,
    wayland_available: bool,
    x11_available: bool,
    mut write_wayland: impl FnMut(&ClipboardImage) -> Result<(), String>,
    mut write_x11: impl FnMut(&ClipboardImage) -> Result<(), String>,
) -> Result<(), String> {
    let mut last_error = None;
    if x11_available {
        match write_x11(image) {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    if wayland_available {
        return write_wayland(image);
    }
    Err(last_error.unwrap_or_else(|| "clipboard display unavailable".into()))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
impl ClipboardWriter for SystemClipboardWriter {
    fn write(&self, _image: ClipboardImage) -> Result<(), ImageError> {
        Err(clipboard_error())
    }
}

#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub async fn run_x11_clipboard_owner_if_requested() -> bool {
    if std::env::var_os(x11::OWNER_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return false;
    }
    let _ = x11::run().await;
    true
}

#[cfg(not(target_os = "linux"))]
pub async fn run_x11_clipboard_owner_if_requested() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn write_wayland_image(image: &ClipboardImage) -> Result<(), String> {
    use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};

    let sources = encode_linux_formats(image)?
        .into_iter()
        .map(|(mime_type, bytes)| MimeSource {
            source: Source::Bytes(bytes.into_boxed_slice()),
            mime_type: MimeType::Specific(mime_type.into()),
        })
        .collect();
    Options::new()
        .copy_multi(sources)
        .map_err(|error| error.to_string())
}

fn opaque_rgb(rgba: &RgbaImage) -> image::RgbImage {
    use image::{Rgb, RgbImage};

    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let pixel = rgba.get_pixel(x, y);
        let alpha = u16::from(pixel[3]);
        Rgb(std::array::from_fn(|channel| {
            ((u16::from(pixel[channel]) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        }))
    })
}

pub fn encode_linux_formats(
    image: &ClipboardImage,
) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let rgba = image::RgbaImage::from_raw(image.width, image.height, image.rgba.clone())
        .ok_or_else(|| "clipboard image invalid".to_string())?;
    let rgb = opaque_rgb(&rgba);
    let encode = |source: DynamicImage, format| {
        let mut output = Cursor::new(Vec::new());
        source
            .write_to(&mut output, format)
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(output.into_inner())
    };
    let png = encode(DynamicImage::ImageRgba8(rgba), ImageFormat::Png)?;
    let bmp = encode(DynamicImage::ImageRgb8(rgb.clone()), ImageFormat::Bmp)?;
    let jpeg = encode(DynamicImage::ImageRgb8(rgb), ImageFormat::Jpeg)?;
    Ok(vec![
        ("image/png", png),
        ("image/bmp", bmp),
        ("image/jpeg", jpeg.clone()),
        ("image/jpg", jpeg),
    ])
}

pub fn decode_png(descriptor: &ResourceDescriptor) -> Result<ClipboardImage, ImageError> {
    if descriptor.mime != crate::models::ResourceMime::Png {
        return Err(ImageError::new(
            "IMAGE_CAPTURE_FORMAT_UNSUPPORTED",
            "Capture resource must be a PNG image",
        ));
    }
    let image = image::load_from_memory_with_format(
        &std::fs::read(&descriptor.path).map_err(|_| clipboard_error())?,
        ImageFormat::Png,
    )
    .map_err(|_| clipboard_error())?
    .to_rgba8();
    Ok(ClipboardImage {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

pub fn clipboard_error() -> ImageError {
    ImageError::new(
        "IMAGE_CLIPBOARD_FAILED",
        "Unable to write image to the clipboard",
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::cell::RefCell;

    use super::{write_linux_image_with, ClipboardImage};

    fn image() -> ClipboardImage {
        ClipboardImage {
            width: 1,
            height: 1,
            rgba: vec![12, 34, 56, 255],
        }
    }

    #[test]
    fn prefers_x11_when_both_displays_are_available() {
        let calls = RefCell::new(Vec::new());

        for _ in 0..2 {
            write_linux_image_with(
                &image(),
                true,
                true,
                |_| {
                    calls.borrow_mut().push("wayland");
                    Ok(())
                },
                |_| {
                    calls.borrow_mut().push("x11");
                    Ok(())
                },
            )
            .unwrap();
        }

        assert_eq!(*calls.borrow(), vec!["x11", "x11"]);
    }

    #[test]
    fn falls_back_to_wayland_when_x11_write_fails() {
        let calls = RefCell::new(Vec::new());

        write_linux_image_with(
            &image(),
            true,
            true,
            |_| {
                calls.borrow_mut().push("wayland");
                Ok(())
            },
            |_| {
                calls.borrow_mut().push("x11");
                Err("x11 unavailable".into())
            },
        )
        .unwrap();

        assert_eq!(*calls.borrow(), vec!["x11", "wayland"]);
    }

    #[test]
    fn pure_wayland_does_not_start_an_x11_owner() {
        write_linux_image_with(
            &image(),
            true,
            false,
            |_| Ok(()),
            |_| panic!("no X11 display"),
        )
        .unwrap();
    }

    #[test]
    fn uses_x11_when_wayland_is_unavailable() {
        let calls = RefCell::new(Vec::new());

        write_linux_image_with(
            &image(),
            false,
            true,
            |_| {
                calls.borrow_mut().push("wayland");
                Ok(())
            },
            |_| {
                calls.borrow_mut().push("x11");
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(*calls.borrow(), vec!["x11"]);
    }

    #[test]
    fn returns_the_last_error_after_all_available_backends_fail() {
        let calls = RefCell::new(Vec::new());

        let error = write_linux_image_with(
            &image(),
            true,
            true,
            |_| {
                calls.borrow_mut().push("wayland");
                Err("wayland unavailable".into())
            },
            |_| {
                calls.borrow_mut().push("x11");
                Err("x11 unavailable".into())
            },
        )
        .unwrap_err();

        assert_eq!(*calls.borrow(), vec!["x11", "wayland"]);
        assert_eq!(error, "wayland unavailable");
    }

    #[test]
    fn rejects_a_session_without_a_clipboard_display() {
        let calls = RefCell::new(Vec::new());

        let error = write_linux_image_with(
            &image(),
            false,
            false,
            |_| {
                calls.borrow_mut().push("wayland");
                Ok(())
            },
            |_| {
                calls.borrow_mut().push("x11");
                Ok(())
            },
        )
        .unwrap_err();

        assert!(calls.borrow().is_empty());
        assert_eq!(error, "clipboard display unavailable");
    }
}
