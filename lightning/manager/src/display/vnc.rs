//! Module: lightning.manager.display.vnc
//! Purpose: Show a guest through QEMU's VNC server, locally or over an SSH tunnel.
//! Created: 2026-12-25
//! Architecture: A small RFB 3.8 client for QEMU only: raw or zlib pixels, pointer shapes, scan-code
//! keys, size requests and sound. The socket itself is private, so no VNC password is involved.
use super::{
    direct::{self, SharedPixels},
    engine::{Button, Change, Cursor, Guest, Input, Key, COORDINATES},
    picture::{Area, Order, Source, PIXEL_BYTES},
    sound,
};
use crate::keys;
use anyhow::{bail, ensure, Context, Result};
use flate2::{Decompress, FlushDecompress, Status};
use hextk::DmabufFrame;
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    path::Path,
    sync::Arc,
    time::Duration,
};

const VERSION: &[u8; 12] = b"RFB 003.008\n";
const NO_SECURITY: u8 = 1;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const READ_BLOCK: usize = 256 * 1024;
const MAX_SIZE: u16 = 16384;
const MAX_CURSOR: u16 = 256;
const MAX_TEXT: usize = 1024 * 1024;

/// Encodings and pseudo-encodings from the RFB registry, as QEMU implements them.
mod encoding {
    pub const RAW: i32 = 0;
    pub const COPY: i32 = 1;
    pub const ZLIB: i32 = 6;
    pub const DESKTOP_SIZE: i32 = -223;
    pub const CURSOR: i32 = -239;
    pub const SCAN_CODES: i32 = -258;
    pub const AUDIO: i32 = -259;
    pub const EXTENDED_SIZE: i32 = -308;
    pub const ALPHA_CURSOR: i32 = -314;
}

/// Message types that the client sends.
mod request {
    pub const PIXEL_FORMAT: u8 = 0;
    pub const ENCODINGS: u8 = 2;
    pub const UPDATE: u8 = 3;
    pub const KEY: u8 = 4;
    pub const POINTER: u8 = 5;
    pub const SIZE: u8 = 251;
    pub const QEMU: u8 = 255;
}

/// Message types that the server sends.
mod reply {
    pub const UPDATE: u8 = 0;
    pub const PALETTE: u8 = 1;
    pub const BELL: u8 = 2;
    pub const TEXT: u8 = 3;
    pub const QEMU: u8 = 255;
}

const QEMU_KEY: u8 = 0;
const QEMU_AUDIO: u8 = 1;
const AUDIO_ENABLE: u16 = 0;
const AUDIO_FORMAT: u16 = 2;
const AUDIO_DATA: u16 = 2;
const AUDIO_SIGNED_16: u8 = 3;

pub struct Vnc {
    stream: UnixStream,
    inbox: Vec<u8>,
    parsed: usize,
    width: u16,
    height: u16,
    pixels: SharedPixels,
    direct_enabled: bool,
    direct: Option<(DmabufFrame, Arc<OwnedFd>)>,
    /// Rectangles still expected in the current update.
    rectangles: u16,
    zlib: Decompress,
    scan_codes: bool,
    sizable: bool,
    wanted: Option<(u16, u16)>,
    pointer: (u16, u16),
    buttons: u8,
}

/// Header of one rectangle in an update.
struct Rectangle {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    encoding: i32,
}

fn short(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn long(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn read_array<const N: usize>(stream: &mut UnixStream) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

impl Vnc {
    pub fn connect(path: &Path, compress: bool, audio: bool) -> Result<Self> {
        let mut stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let (width, height) = handshake(&mut stream)?;
        let mut vnc = Self {
            stream,
            inbox: Vec::new(),
            parsed: 0,
            width: 0,
            height: 0,
            pixels: SharedPixels::default(),
            direct_enabled: false,
            direct: None,
            rectangles: 0,
            zlib: Decompress::new(true),
            scan_codes: false,
            sizable: false,
            wanted: None,
            pointer: (0, 0),
            buttons: 0,
        };
        vnc.set_size(width, height)?;
        vnc.introduce(compress, audio)?;
        vnc.stream.set_nonblocking(true)?;
        Ok(vnc)
    }

    fn set_size(&mut self, width: u16, height: u16) -> Result<()> {
        ensure!(
            width <= MAX_SIZE && height <= MAX_SIZE,
            "Invalid guest display size"
        );
        self.width = width;
        self.height = height;
        let stride = self.stride();
        self.pixels = SharedPixels::new(stride * usize::from(height));
        self.direct = (self.direct_enabled && width > 0 && height > 0)
            .then(|| {
                self.pixels
                    .export_dmabuf(width.into(), height.into(), stride as u32)
            })
            .flatten();
        Ok(())
    }

    /// Choose the pixel format and features, then ask for the first picture and sound.
    fn introduce(&mut self, compress: bool, audio: bool) -> Result<()> {
        const BITS: u8 = 32;
        const DEPTH: u8 = 24;
        const TRUE_COLOR: u8 = 1;
        let mut message = vec![request::PIXEL_FORMAT, 0, 0, 0, BITS, DEPTH, 0, TRUE_COLOR];
        // Eight bits per channel with blue in the lowest byte.
        message.extend([0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
        self.send(&message)?;
        let mut encodings = vec![
            encoding::COPY,
            encoding::RAW,
            encoding::ALPHA_CURSOR,
            encoding::CURSOR,
            encoding::EXTENDED_SIZE,
            encoding::DESKTOP_SIZE,
            encoding::SCAN_CODES,
        ];
        if audio { encodings.push(encoding::AUDIO); }

        if compress {
            encodings.insert(0, encoding::ZLIB);
        }
        let mut message = vec![request::ENCODINGS, 0];
        message.extend((encodings.len() as u16).to_be_bytes());
        message.extend(encodings.iter().flat_map(|encoding| encoding.to_be_bytes()));
        self.send(&message)?;
        self.ask(false)
    }

    fn ask(&mut self, incremental: bool) -> Result<()> {
        let mut message = vec![request::UPDATE, u8::from(incremental), 0, 0, 0, 0];
        message.extend(self.width.to_be_bytes());
        message.extend(self.height.to_be_bytes());
        self.send(&message)
    }

    /// Write everything. The socket does not block, so a full one is waited for.
    fn send(&mut self, mut message: &[u8]) -> Result<()> {
        while !message.is_empty() {
            match self.stream.write(message) {
                Ok(0) => bail!("The guest display was closed."),
                Ok(sent) => message = &message[sent..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let mut file = libc::pollfd {
                        fd: self.stream.as_raw_fd(),
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    let limit = WRITE_TIMEOUT.as_millis() as i32;
                    // SAFETY: one valid descriptor entry that outlives the call.
                    let ready = unsafe { libc::poll(&mut file, 1, limit) };
                    ensure!(ready != 0, "The guest display does not respond.");
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Take a block of input, or nothing until all of it has arrived.
    fn take(&mut self, length: usize) -> Option<std::ops::Range<usize>> {
        let start = self.parsed;
        let end = start.checked_add(length)?;

        if end > self.inbox.len() {
            return None;
        }
        self.parsed = end;
        Some(start..end)
    }

    fn peek(&self, length: usize) -> Option<&[u8]> {
        self.inbox.get(self.parsed..self.parsed + length)
    }

    /// Handle one complete message or rectangle. Returns false when more input is needed.
    fn step(&mut self, changes: &mut Vec<Change>) -> Result<bool> {
        let before = self.parsed;
        let complete = if self.rectangles > 0 {
            self.rectangle(changes)?
        } else {
            self.message(changes)?
        };

        if complete.is_none() {
            self.parsed = before;
        }
        Ok(complete.is_some())
    }

    fn message(&mut self, changes: &mut Vec<Change>) -> Result<Option<()>> {
        const PALETTE_ENTRY: usize = 6;
        let Some(kind) = self.peek(1).map(|bytes| bytes[0]) else {
            return Ok(None);
        };
        Ok(match kind {
            reply::UPDATE => self.take(4).map(|range| {
                self.rectangles = short(&self.inbox[range][2..]);
            }),
            reply::PALETTE => match self.peek(6).map(|bytes| short(&bytes[4..])) {
                Some(count) => self
                    .take(6 + usize::from(count) * PALETTE_ENTRY)
                    .map(|_| ()),
                None => None,
            },
            reply::BELL => self.take(1).map(|_| ()),
            reply::TEXT => match self.peek(8).map(|bytes| long(&bytes[4..]) as usize) {
                Some(length) => {
                    ensure!(length <= MAX_TEXT, "Oversized guest clipboard text");
                    self.take(8 + length).map(|_| ())
                }
                None => None,
            },
            reply::QEMU => self.sound(changes)?,
            other => bail!("Unknown display message {other}"),
        })
    }

    fn sound(&mut self, changes: &mut Vec<Change>) -> Result<Option<()>> {
        let Some(head) = self.peek(4) else {
            return Ok(None);
        };
        ensure!(head[1] == QEMU_AUDIO, "Unknown QEMU display message");

        if short(&head[2..]) != AUDIO_DATA {
            return Ok(self.take(4).map(|_| ()));
        }
        let Some(length) = self.peek(8).map(|bytes| long(&bytes[4..]) as usize) else {
            return Ok(None);
        };
        ensure!(length <= MAX_TEXT, "Oversized sound block");
        Ok(self.take(8 + length).map(|range| {
            changes.push(Change::Sound(self.inbox[range][8..].to_vec()));
        }))
    }

    fn rectangle(&mut self, changes: &mut Vec<Change>) -> Result<Option<()>> {
        const HEADER: usize = 12;
        let Some(range) = self.take(HEADER) else {
            return Ok(None);
        };
        let head = &self.inbox[range];
        let rectangle = Rectangle {
            x: short(head),
            y: short(&head[2..]),
            width: short(&head[4..]),
            height: short(&head[6..]),
            encoding: long(&head[8..]) as i32,
        };
        let done = match rectangle.encoding {
            encoding::RAW => self.raw(&rectangle, changes)?,
            encoding::COPY => self.copy(&rectangle, changes)?,
            encoding::ZLIB => self.compressed(&rectangle, changes)?,
            encoding::CURSOR => self.cursor(&rectangle, changes)?,
            encoding::ALPHA_CURSOR => self.alpha_cursor(&rectangle, changes)?,
            encoding::DESKTOP_SIZE => {
                self.resized(rectangle.width, rectangle.height, changes)?;
                Some(())
            }
            encoding::EXTENDED_SIZE => self.extended_size(&rectangle, changes)?,
            encoding::SCAN_CODES => {
                self.scan_codes = true;
                Some(())
            }
            encoding::AUDIO => {
                self.start_sound()?;
                Some(())
            }
            other => bail!("Unknown display encoding {other}"),
        };

        if done.is_some() {
            self.rectangles -= 1;

            if self.rectangles == 0 {
                if let Some((_, dmabuf)) = &self.direct {
                    direct::finish_cpu_write(dmabuf);
                }
                changes.push(Change::Frame);
            }
        }
        Ok(done)
    }

    fn inside(&self, rectangle: &Rectangle) -> Result<Area> {
        ensure!(
            u32::from(rectangle.x) + u32::from(rectangle.width) <= u32::from(self.width)
                && u32::from(rectangle.y) + u32::from(rectangle.height) <= u32::from(self.height),
            "A display update lies outside the guest's screen"
        );
        Ok(Area {
            x: rectangle.x.into(),
            y: rectangle.y.into(),
            width: rectangle.width.into(),
            height: rectangle.height.into(),
        })
    }

    fn stride(&self) -> usize {
        // 256-byte row alignment matches AMD/Intel linear DMA-BUF pitch requirements.
        (usize::from(self.width) * PIXEL_BYTES).div_ceil(256) * 256
    }

    fn raw(&mut self, rectangle: &Rectangle, changes: &mut Vec<Change>) -> Result<Option<()>> {
        let area = self.inside(rectangle)?;
        let row = area.width as usize * PIXEL_BYTES;
        let Some(range) = self.take(row * area.height as usize) else {
            return Ok(None);
        };
        let stride = self.stride();
        store(self.pixels.as_mut_slice(), stride, area, &self.inbox[range]);
        changes.push(Change::Damage(area));
        Ok(Some(()))
    }

    fn compressed(
        &mut self,
        rectangle: &Rectangle,
        changes: &mut Vec<Change>,
    ) -> Result<Option<()>> {
        let area = self.inside(rectangle)?;
        let Some(length) = self.take(4).map(|range| long(&self.inbox[range]) as usize) else {
            return Ok(None);
        };
        let Some(range) = self.take(length) else {
            return Ok(None);
        };
        let size = area.width as usize * PIXEL_BYTES * area.height as usize;
        let mut pixels = Vec::with_capacity(size);
        let mut input = &self.inbox[range];

        // The stream continues between rectangles, so it never reports its end here.
        while pixels.len() < size && !input.is_empty() {
            let (read, written) = (self.zlib.total_in(), pixels.len());
            let status = self
                .zlib
                .decompress_vec(input, &mut pixels, FlushDecompress::Sync)?;
            let read = (self.zlib.total_in() - read) as usize;
            input = &input[read..];
            ensure!(
                status != Status::StreamEnd && (read > 0 || pixels.len() > written),
                "Broken compressed display update"
            );
        }
        ensure!(pixels.len() == size, "Incomplete compressed display update");
        let stride = self.stride();
        store(self.pixels.as_mut_slice(), stride, area, &pixels);
        changes.push(Change::Damage(area));
        Ok(Some(()))
    }

    fn copy(&mut self, rectangle: &Rectangle, changes: &mut Vec<Change>) -> Result<Option<()>> {
        let area = self.inside(rectangle)?;
        let Some(range) = self.take(4) else {
            return Ok(None);
        };
        let from = Rectangle {
            x: short(&self.inbox[range.clone()]),
            y: short(&self.inbox[range][2..]),
            ..*rectangle
        };
        let from = self.inside(&from)?;
        let stride = self.stride();
        let row = area.width as usize * PIXEL_BYTES;
        let start = |area: Area, line: u32| {
            (area.y + line) as usize * stride + area.x as usize * PIXEL_BYTES
        };

        let pixels = self.pixels.as_mut_slice();
        for index in 0..area.height {
            // Overlapping rows are copied from the side that is overwritten last.
            let line = if from.y < area.y {
                area.height - 1 - index
            } else {
                index
            };
            let first = start(from, line);
            pixels.copy_within(first..first + row, start(area, line));
        }
        changes.push(Change::Damage(area));
        Ok(Some(()))
    }

    fn cursor(&mut self, rectangle: &Rectangle, changes: &mut Vec<Change>) -> Result<Option<()>> {
        check_cursor(rectangle)?;
        let width = usize::from(rectangle.width);
        let count = width * usize::from(rectangle.height);
        let mask_row = width.div_ceil(8);
        let mask = mask_row * usize::from(rectangle.height);
        let Some(range) = self.take(count * PIXEL_BYTES + mask) else {
            return Ok(None);
        };
        let (colors, mask) = self.inbox[range].split_at(count * PIXEL_BYTES);
        let pixels = colors
            .chunks_exact(PIXEL_BYTES)
            .enumerate()
            .map(|(index, pixel)| {
                let (x, y) = (index % width, index / width);
                let shown = mask[y * mask_row + x / 8] & (0x80 >> (x % 8)) != 0;
                [pixel[2], pixel[1], pixel[0], if shown { 255 } else { 0 }]
            })
            .collect();
        changes.push(shape(rectangle, pixels));
        Ok(Some(()))
    }

    fn alpha_cursor(
        &mut self,
        rectangle: &Rectangle,
        changes: &mut Vec<Change>,
    ) -> Result<Option<()>> {
        check_cursor(rectangle)?;
        let count = usize::from(rectangle.width) * usize::from(rectangle.height);
        let Some(range) = self.take(4 + count * PIXEL_BYTES) else {
            return Ok(None);
        };
        let bytes = &self.inbox[range];
        ensure!(
            long(bytes) as i32 == encoding::RAW,
            "Unknown pointer shape encoding"
        );
        let pixels = bytes[4..]
            .chunks_exact(PIXEL_BYTES)
            .map(|pixel| {
                // The colours arrive multiplied by their alpha.
                let alpha = u32::from(pixel[3]);
                let straight = |color: u8| {
                    (u32::from(color) * 255 + alpha / 2)
                        .checked_div(alpha)
                        .unwrap_or(0)
                        .min(255) as u8
                };
                [
                    straight(pixel[0]),
                    straight(pixel[1]),
                    straight(pixel[2]),
                    pixel[3],
                ]
            })
            .collect();
        changes.push(shape(rectangle, pixels));
        Ok(Some(()))
    }

    fn resized(&mut self, width: u16, height: u16, changes: &mut Vec<Change>) -> Result<()> {
        if (width, height) != (self.width, self.height) {
            self.set_size(width, height)?;
            changes.push(Change::Resized);
            self.ask(false)?;
        }
        Ok(())
    }

    fn extended_size(
        &mut self,
        rectangle: &Rectangle,
        changes: &mut Vec<Change>,
    ) -> Result<Option<()>> {
        const SCREEN: usize = 16;
        let Some(screens) = self.peek(1).map(|bytes| usize::from(bytes[0])) else {
            return Ok(None);
        };

        if self.take(4 + screens * SCREEN).is_none() {
            return Ok(None);
        }
        self.sizable = true;
        // A non-zero second field reports that the last size request was refused.
        if rectangle.y == 0 {
            self.resized(rectangle.width, rectangle.height, changes)?;
        }
        self.ask_size()?;
        Ok(Some(()))
    }

    /// Send the wanted size once the server has said that it accepts requests.
    fn ask_size(&mut self) -> Result<()> {
        let Some((width, height)) = self.wanted.filter(|_| self.sizable) else {
            return Ok(());
        };
        self.wanted = None;

        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        let mut message = vec![request::SIZE, 0];
        message.extend(width.to_be_bytes());
        message.extend(height.to_be_bytes());
        // One screen, no padding, identifier zero at the origin.
        message.extend([1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        message.extend(width.to_be_bytes());
        message.extend(height.to_be_bytes());
        message.extend([0; 4]);
        self.send(&message)
    }

    fn start_sound(&mut self) -> Result<()> {
        let mut message = vec![request::QEMU, QEMU_AUDIO];
        message.extend(AUDIO_FORMAT.to_be_bytes());
        message.extend([AUDIO_SIGNED_16, sound::CHANNELS]);
        message.extend(sound::RATE.to_be_bytes());
        message.extend([request::QEMU, QEMU_AUDIO]);
        message.extend(AUDIO_ENABLE.to_be_bytes());
        self.send(&message)
    }

    fn key(&mut self, key: Key) -> Result<()> {
        let message = match keys::scan_code(key.evdev).filter(|_| self.scan_codes) {
            Some(code) => {
                let mut message = vec![request::QEMU, QEMU_KEY];
                message.extend(u16::from(key.down).to_be_bytes());
                message.extend(key.symbol.to_be_bytes());
                message.extend(code.to_be_bytes());
                message
            }
            None => {
                let mut message = vec![request::KEY, u8::from(key.down), 0, 0];
                message.extend(key.symbol.to_be_bytes());
                message
            }
        };
        self.send(&message)
    }

    fn point(&mut self, buttons: u8) -> Result<()> {
        let mut message = vec![request::POINTER, buttons];
        message.extend(self.pointer.0.to_be_bytes());
        message.extend(self.pointer.1.to_be_bytes());
        self.send(&message)
    }
}

fn check_cursor(rectangle: &Rectangle) -> Result<()> {
    ensure!(
        rectangle.width <= MAX_CURSOR && rectangle.height <= MAX_CURSOR,
        "Invalid cursor size"
    );
    Ok(())
}

/// The rectangle's position is the pointer's hot spot. An empty shape hides the pointer.
fn shape(rectangle: &Rectangle, pixels: Vec<[u8; 4]>) -> Change {
    if pixels.is_empty() {
        return Change::Cursor(None);
    }
    Change::Cursor(Some(Cursor {
        width: rectangle.width.into(),
        height: rectangle.height.into(),
        hot: (
            rectangle.x.min(rectangle.width - 1).into(),
            rectangle.y.min(rectangle.height - 1).into(),
        ),
        pixels,
    }))
}

fn store(pixels: &mut [u8], stride: usize, area: Area, bytes: &[u8]) {
    let row = area.width as usize * PIXEL_BYTES;

    if row == 0 {
        return;
    }
    for (index, line) in bytes.chunks_exact(row).enumerate() {
        let start = (area.y as usize + index) * stride + area.x as usize * PIXEL_BYTES;
        pixels[start..start + row].copy_from_slice(line);
    }
}

/// Agree on RFB 3.8 without a password and return the guest's size.
fn handshake(stream: &mut UnixStream) -> Result<(u16, u16)> {
    const SHARED: u8 = 1;
    let version = read_array::<12>(stream)?;
    ensure!(version.starts_with(b"RFB 003."), "Not a VNC server");
    stream.write_all(VERSION)?;
    let [count] = read_array(stream)?;
    let mut offered = vec![0; usize::from(count)];
    stream.read_exact(&mut offered)?;
    ensure!(
        offered.contains(&NO_SECURITY),
        "The guest display asks for a password"
    );
    stream.write_all(&[NO_SECURITY])?;
    ensure!(
        read_array::<4>(stream)? == [0; 4],
        "The guest display refused the connection"
    );
    stream.write_all(&[SHARED])?;
    let head = read_array::<24>(stream)?;
    let name = long(&head[20..]) as usize;
    ensure!(name <= MAX_TEXT, "Invalid guest display name");
    io::copy(&mut Read::by_ref(stream).take(name as u64), &mut io::sink())
        .context("Incomplete guest display name")?;
    Ok((short(&head), short(&head[2..])))
}

impl Guest for Vnc {
    fn fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }

    fn read(&mut self, changes: &mut Vec<Change>) -> Result<bool> {
        let mut open = true;

        loop {
            let length = self.inbox.len();
            self.inbox.resize(length + READ_BLOCK, 0);
            let read = self.stream.read(&mut self.inbox[length..]);
            self.inbox.truncate(length + *read.as_ref().unwrap_or(&0));

            match read {
                Ok(0) => {
                    open = false;
                    break;
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error.into()),
            }
        }
        while self.step(changes)? {}

        self.inbox.drain(..self.parsed);
        self.parsed = 0;
        Ok(open)
    }

    fn source(&mut self) -> Option<Source<'_>> {
        (self.width > 0 && self.height > 0).then(|| Source {
            width: self.width.into(),
            height: self.height.into(),
            stride: self.stride(),
            order: Order::Blue,
            flipped: false,
            bytes: self.pixels.as_slice(),
        })
    }

    fn size(&self) -> Option<(u32, u32)> {
        (self.width > 0 && self.height > 0).then(|| (self.width.into(), self.height.into()))
    }

    fn direct(&self) -> Option<DmabufFrame> {
        self.direct.as_ref().map(|(frame, _)| frame.clone())
    }

    fn set_direct(&mut self, direct: bool, _modifiers: bool) -> Result<()> {
        self.direct_enabled = direct;
        if direct {
            if self.direct.is_none() && self.width > 0 && self.height > 0 {
                self.direct = self.pixels.export_dmabuf(
                    self.width.into(),
                    self.height.into(),
                    self.stride() as u32,
                );
            }
        } else {
            self.direct = None;
        }
        Ok(())
    }

    fn pause_when_covered(&self) -> bool {
        true
    }

    fn shown(&mut self) -> Result<()> {
        self.ask(true)
    }

    fn input(&mut self, input: &Input) -> Result<()> {
        const WHEEL_UP: u8 = 1 << 3;
        const WHEEL_LEFT: u8 = 1 << 5;
        match input {
            Input::Key(key) => self.key(*key),
            Input::Pointer { x, y } => {
                let scale = |value: u32, size: u16| {
                    let last = u32::from(size.saturating_sub(1));
                    ((value.min(COORDINATES) * last + COORDINATES / 2) / COORDINATES) as u16
                };
                self.pointer = (scale(*x, self.width), scale(*y, self.height));
                self.point(self.buttons)
            }
            Input::Button { button, down } => {
                let bit = match button {
                    Button::Left => 1,
                    Button::Middle => 1 << 1,
                    Button::Right => 1 << 2,
                    // RFB's basic pointer message has no further buttons.
                    Button::Side | Button::Extra => return Ok(()),
                };
                self.buttons = if *down {
                    self.buttons | bit
                } else {
                    self.buttons & !bit
                };
                self.point(self.buttons)
            }
            Input::Wheel { horizontal, steps } => {
                let first = if *horizontal { WHEEL_LEFT } else { WHEEL_UP };
                let bit = if *steps > 0 { first << 1 } else { first };

                for _ in 0..steps.unsigned_abs() {
                    self.point(self.buttons | bit)?;
                    self.point(self.buttons)?;
                }
                Ok(())
            }
            // The guest helper learns this from the shared drag state instead.
            Input::Armed(_) => Ok(()),
        }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let limit = |value: u32| value.min(MAX_SIZE.into()) as u16;

        if width > 0 && height > 0 {
            self.wanted = Some((limit(width), limit(height)));
            self.ask_size()?;
        }
        Ok(())
    }
}
