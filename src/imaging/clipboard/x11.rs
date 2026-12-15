use super::ClipboardImage;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{unix::AsyncFd, AsyncReadExt, AsyncWriteExt};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::{xproto::*, Event};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

x11rb::atom_manager! {
    Atoms: Cookies {
        CLIPBOARD,
        TARGETS,
        PNG: b"image/png",
        JPEG: b"image/jpeg",
        JPG: b"image/jpg",
        BMP: b"image/bmp",
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) const OWNER_ENV: &str = "ATIMAGE_X11_CLIPBOARD_OWNER";
static HELPER: Mutex<Option<Helper>> = Mutex::new(None);

struct Helper {
    child: Child,
    socket: UnixStream,
}

impl Helper {
    fn start() -> io::Result<Self> {
        let (socket, peer) = UnixStream::pair()?;
        let timeout = Some(Duration::from_secs(5));
        socket.set_read_timeout(timeout)?;
        socket.set_write_timeout(timeout)?;
        let child = Command::new(std::env::current_exe()?)
            .env(OWNER_ENV, "1")
            .stdin(OwnedFd::from(peer))
            .stdout(Stdio::null())
            .spawn()?;
        Ok(Self { child, socket })
    }

    fn update(&mut self, image: &ClipboardImage) -> io::Result<()> {
        self.socket.write_all(&image.width.to_be_bytes())?;
        self.socket.write_all(&image.height.to_be_bytes())?;
        self.socket.write_all(&image.rgba)?;
        let mut ack = [0];
        self.socket.read_exact(&mut ack)?;
        if ack != [1] {
            return Err(io::Error::other("invalid clipboard acknowledgement"));
        }
        Ok(())
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn frame_size(width: u32, height: u32) -> io::Result<usize> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0
        || pixels > super::super::MAX_PIXELS
        || width > super::super::MAX_DIMENSION
        || height > super::super::MAX_DIMENSION
    {
        return Err(io::Error::other("invalid clipboard dimensions"));
    }
    Ok((pixels * 4) as usize)
}

pub(super) fn write(image: &ClipboardImage) -> std::result::Result<(), String> {
    if frame_size(image.width, image.height).map_err(|e| e.to_string())? != image.rgba.len() {
        return Err("invalid RGBA buffer".into());
    }
    let mut slot = HELPER.lock().map_err(|_| "clipboard unavailable")?;
    if let Some(helper) = slot.as_mut() {
        if helper.update(image).is_ok() {
            return Ok(());
        }
        *slot = None;
    }
    let mut helper = Helper::start().map_err(|e| e.to_string())?;
    helper.update(image).map_err(|e| e.to_string())?;
    *slot = Some(helper);
    Ok(())
}

struct Owner {
    conn: RustConnection,
    window: Window,
    atoms: Atoms,
}

impl Owner {
    fn new() -> Result<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let window = conn.generate_id()?;
        let atoms = Atoms::new(&conn)?.reply()?;
        conn.create_window(
            0,
            window,
            conn.setup().roots[screen].root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &Default::default(),
        )?
        .check()?;
        Ok(Self {
            conn,
            window,
            atoms,
        })
    }

    fn owns_clipboard(&self) -> Result<bool> {
        Ok(self
            .conn
            .get_selection_owner(self.atoms.CLIPBOARD)?
            .reply()?
            .owner
            == self.window)
    }

    fn claim(&self) -> Result<()> {
        self.conn
            .set_selection_owner(self.window, self.atoms.CLIPBOARD, CURRENT_TIME)?
            .check()?;
        if !self.owns_clipboard()? {
            return Err("X11 clipboard claim failed".into());
        }
        Ok(())
    }

    fn respond(&self, request: SelectionRequestEvent, png: &[u8]) -> Result<()> {
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let success = self.convert(&request, property, png).is_ok();
        self.conn
            .send_event(
                false,
                request.requestor,
                EventMask::NO_EVENT,
                SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: request.time,
                    requestor: request.requestor,
                    selection: request.selection,
                    target: request.target,
                    property: if success { property } else { NONE },
                },
            )?
            .ignore_error();
        self.conn.flush()?;
        Ok(())
    }

    fn convert(&self, request: &SelectionRequestEvent, property: Atom, png: &[u8]) -> Result<()> {
        let a = &self.atoms;
        let target = request.target;
        if target == a.TARGETS {
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    AtomEnum::ATOM,
                    &[a.TARGETS, a.PNG, a.BMP, a.JPEG, a.JPG],
                )?
                .check()?;
            return Ok(());
        }
        let mut encoded = std::io::Cursor::new(Vec::new());
        let bytes = if target == a.PNG {
            png
        } else {
            let format = if target == a.BMP {
                image::ImageFormat::Bmp
            } else if target == a.JPEG || target == a.JPG {
                image::ImageFormat::Jpeg
            } else {
                return Err("unsupported target".into());
            };
            let rgba =
                image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgba8();
            super::opaque_rgb(&rgba).write_to(&mut encoded, format)?;
            encoded.get_ref()
        };

        // Complete one property before notifying the reader, even across BIG-REQUESTS limits.
        let mut mode = PropMode::REPLACE;
        for chunk in bytes.chunks(self.conn.maximum_request_bytes() - 28) {
            self.conn
                .change_property8(mode, request.requestor, property, target, chunk)?
                .check()?;
            mode = PropMode::APPEND;
        }
        Ok(())
    }
}

pub(super) async fn run() -> Result<()> {
    let socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    socket.set_nonblocking(true)?;
    let mut socket = tokio::net::UnixStream::from_std(socket)?;
    let owner = Owner::new()?;
    // SAFETY: the borrowed X11 socket stays open and unchanged until registration drops.
    let events =
        unsafe { AsyncFd::register(owner.conn.stream().as_fd()) }.map_err(io::Error::from)?;
    let mut current: Option<Vec<u8>> = None;
    loop {
        // X11 replies can queue events inside x11rb before the fd is readable again.
        while let Some(event) = owner.conn.poll_for_event()? {
            match event {
                Event::SelectionRequest(req)
                    if req.response_type == SELECTION_REQUEST_EVENT
                        && req.owner == owner.window
                        && req.selection == owner.atoms.CLIPBOARD =>
                {
                    if let Some(ref png) = current {
                        owner.respond(req, png)?;
                    }
                }
                Event::SelectionClear(_) if !owner.owns_clipboard()? => current = None,
                _ => {}
            }
        }
        let mut header = [0; 8];
        tokio::select! {
            ready = events.readable() => ready?.clear_ready(),
            count = socket.read(&mut header) => {
                let count = count?;
                if count == 0 { return Ok(()); }
                socket.read_exact(&mut header[count..]).await?;
                let width = u32::from_be_bytes(header[..4].try_into()?);
                let height = u32::from_be_bytes(header[4..].try_into()?);
                let mut rgba = vec![0; frame_size(width, height)?];
                socket.read_exact(&mut rgba).await?;
                let mut png = Vec::new();
                image::ImageEncoder::write_image(
                    image::codecs::png::PngEncoder::new(&mut png),
                    &rgba, width, height, image::ExtendedColorType::Rgba8,
                )?;
                owner.claim()?;
                current = Some(png);
                socket.write_all(&[1]).await?;
            }
        }
    }
}
