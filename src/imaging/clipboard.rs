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

pub fn replace_owner_with_retry<T>(
    owner: &mut Option<T>,
    attempts: usize,
    mut start_candidate: impl FnMut() -> Result<T, String>,
    mut stop_owner: impl FnMut(&mut T),
    mut wait_before_retry: impl FnMut(),
) -> Result<(), String> {
    let attempts = attempts.max(1);
    let mut last_error = None;
    for attempt in 0..attempts {
        match start_candidate() {
            Ok(candidate) => {
                let previous = owner.replace(candidate);
                if let Some(mut previous) = previous {
                    stop_owner(&mut previous);
                }
                return Ok(());
            }
            Err(error) => {
                last_error = Some(error);
                if attempt + 1 < attempts {
                    wait_before_retry();
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| "clipboard owner unavailable".into()))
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
            write_x11_image,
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
    if wayland_available {
        match write_wayland(image) {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    if x11_available {
        return write_x11(image);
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
const X11_OWNER_ENV: &str = "ATIMAGE_X11_CLIPBOARD_OWNER";
#[cfg(target_os = "linux")]
const X11_OWNER_ATTEMPTS: usize = 3;
#[cfg(target_os = "linux")]
static X11_OWNER: std::sync::OnceLock<std::sync::Mutex<Option<std::process::Child>>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
fn write_x11_image(image: &ClipboardImage) -> Result<(), String> {
    let encoded = image.encode_png().map_err(|error| error.message)?;
    let owner = X11_OWNER.get_or_init(|| std::sync::Mutex::new(None));
    let mut owner = owner
        .lock()
        .map_err(|_| "clipboard owner unavailable".to_string())?;
    replace_owner_with_retry(
        &mut owner,
        X11_OWNER_ATTEMPTS,
        || start_x11_owner(&encoded),
        stop_x11_owner,
        || std::thread::sleep(std::time::Duration::from_millis(40)),
    )
}

#[cfg(target_os = "linux")]
fn start_x11_owner(encoded: &[u8]) -> Result<std::process::Child, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut child = Command::new(executable)
        .env(X11_OWNER_ENV, "1")
        .env("GDK_BACKEND", "x11")
        .env(
            "ATIMAGE_CLIPBOARD_PARENT_PID",
            std::process::id().to_string(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let ready = (|| {
        child
            .stdin
            .take()
            .ok_or_else(|| "clipboard owner stdin unavailable".to_string())?
            .write_all(encoded)
            .map_err(|error| error.to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "clipboard owner stdout unavailable".to_string())?;
        let mut response = String::new();
        BufReader::new(stdout)
            .read_line(&mut response)
            .map_err(|error| error.to_string())?;
        if response.trim() == "READY" {
            Ok(())
        } else {
            Err("clipboard owner failed".to_string())
        }
    })();
    if let Err(error) = ready {
        stop_x11_owner(&mut child);
        return Err(error);
    }
    Ok(child)
}

#[cfg(target_os = "linux")]
fn stop_x11_owner(owner: &mut std::process::Child) {
    let _ = owner.kill();
    let _ = owner.wait();
}

#[cfg(target_os = "linux")]
pub fn run_x11_clipboard_owner_if_requested() -> bool {
    if std::env::var_os(X11_OWNER_ENV).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return false;
    }
    if run_x11_clipboard_owner().is_err() {
        println!("ERROR clipboard owner failed");
    }
    true
}

#[cfg(not(target_os = "linux"))]
pub fn run_x11_clipboard_owner_if_requested() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn run_x11_clipboard_owner() -> Result<(), String> {
    use std::io::{Read, Write};

    gtk::init().map_err(|error| error.to_string())?;
    let mut encoded = Vec::new();
    std::io::stdin()
        .read_to_end(&mut encoded)
        .map_err(|error| error.to_string())?;
    let image = image::load_from_memory(&encoded)
        .map_err(|error| error.to_string())?
        .to_rgba8();
    let (width, height) = image.dimensions();
    let width = i32::try_from(width).map_err(|_| "clipboard width unavailable".to_string())?;
    let height = i32::try_from(height).map_err(|_| "clipboard height unavailable".to_string())?;
    let stride = width
        .checked_mul(4)
        .ok_or_else(|| "clipboard stride unavailable".to_string())?;
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_mut_slice(
        image.into_raw(),
        gtk::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width,
        height,
        stride,
    );
    let display =
        gtk::gdk::Display::default().ok_or_else(|| "X11 display unavailable".to_string())?;
    let clipboard =
        gtk::Clipboard::default(&display).ok_or_else(|| "X11 clipboard unavailable".to_string())?;
    clipboard.set_image(&pixbuf);
    display.flush();
    let parent_pid = std::env::var("ATIMAGE_CLIPBOARD_PARENT_PID").unwrap_or_default();
    gtk::glib::timeout_add_seconds_local(1, move || {
        if parent_pid.is_empty() || std::path::Path::new("/proc").join(&parent_pid).exists() {
            gtk::glib::ControlFlow::Continue
        } else {
            gtk::main_quit();
            gtk::glib::ControlFlow::Break
        }
    });
    println!("READY");
    std::io::stdout()
        .flush()
        .map_err(|error| error.to_string())?;
    gtk::main();
    Ok(())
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

pub fn encode_linux_formats(
    image: &ClipboardImage,
) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    use image::{Rgb, RgbImage};

    let rgba = image::RgbaImage::from_raw(image.width, image.height, image.rgba.clone())
        .ok_or_else(|| "clipboard image invalid".to_string())?;
    let rgb = RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let pixel = rgba.get_pixel(x, y);
        let alpha = u16::from(pixel[3]);
        Rgb(std::array::from_fn(|channel| {
            ((u16::from(pixel[channel]) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        }))
    });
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
    fn prefers_wayland_when_both_displays_are_available() {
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

        assert_eq!(*calls.borrow(), vec!["wayland", "wayland"]);
    }

    #[test]
    fn falls_back_to_x11_when_wayland_write_fails() {
        let calls = RefCell::new(Vec::new());

        write_linux_image_with(
            &image(),
            true,
            true,
            |_| {
                calls.borrow_mut().push("wayland");
                Err("wayland unavailable".into())
            },
            |_| {
                calls.borrow_mut().push("x11");
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(*calls.borrow(), vec!["wayland", "x11"]);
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

        assert_eq!(*calls.borrow(), vec!["wayland", "x11"]);
        assert_eq!(error, "x11 unavailable");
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
