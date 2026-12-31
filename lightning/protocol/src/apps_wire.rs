//! Module: lightning.protocol.apps_wire
//! Purpose: Bound the application-window stream shared by the host and guest agent.
//! Created: 2026-10-08
//! Architecture: Authentication belongs to the existing tools connection; all lengths
//! and image dimensions are checked before allocating or forwarding guest data.
use std::io::{self, Read, Write};

pub const OPERATION: u8 = 5;
// A single authenticated session carries successive updates while sharing.
pub const STREAM: u8 = 6;
/// Adds the native maximize state to the window inventory, independent of pixel updates.
pub const WINDOW_STREAM: u8 = 27;
/// Owned dialogs, minimize/restore and window-relative file drops.
pub const APP_STREAM: u8 = 28;
/// Adds per-application taskbar icons, host-driven maximize, shared drag exit, and dirty-strip frames.
pub const APP_STREAM_V2: u8 = 29;
pub const MAX_WINDOWS: usize = 32;
pub const MAX_SHARED: usize = 4;
pub const MAX_WIDTH: u32 = 4096;
pub const MAX_HEIGHT: u32 = 2160;
pub const MAX_ICON_EDGE: u32 = 64;

/// WinUI popup surfaces can carry a title just like a normal top-level window.
pub fn popup_title(title: &str) -> bool {
    title.eq_ignore_ascii_case("PopupHost")
}
pub const MAX_INPUT: usize = 128;
pub const MAX_TEXT: usize = 2048;
pub const TICK_MS: u64 = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AppWindow {
    pub id: u64,
    pub application: String,
    pub title: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub maximized: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub owner: u64,
    #[cfg_attr(feature = "serde", serde(default))]
    pub minimized: bool,
    /// Visible window rectangle on the guest desktop in physical pixels, when known.
    #[cfg_attr(feature = "serde", serde(default))]
    pub x: i32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub y: i32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub width: u32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub height: u32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub dpi: u32,
    /// True when the window is completely unobstructed on the primary guest display
    /// and can be cropped directly from the host's zero-copy GPU DMA-BUF scanout.
    #[cfg_attr(feature = "serde", serde(default))]
    pub direct: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AppIcon {
    pub application: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Frame {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub dpi: u32,
    pub rgb: Vec<u8>,
}

#[derive(Clone, Debug)]
pub enum FrameUpdate {
    Full(Frame),
    Strip {
        id: u64,
        width: u32,
        height: u32,
        dpi: u32,
        y: u32,
        rows: u32,
        rgb: Vec<u8>,
    },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Input {
    pub id: u64,
    pub kind: u32,
    pub a: u32,
    pub b: u32,
}

pub const POINTER: u32 = 1;
pub const BUTTON_DOWN: u32 = 2;
pub const BUTTON_UP: u32 = 3;
pub const KEY_DOWN: u32 = 4;
pub const KEY_UP: u32 = 5;
pub const TEXT: u32 = 6;
pub const RELEASE: u32 = 7;
pub const WHEEL: u32 = 8;
pub const RESIZE: u32 = 9;
pub const SCALE: u32 = 10; // Accepted from older managers.
pub const CLOSE_WINDOW: u32 = 11;
pub const RESTORE_WINDOW: u32 = 12;
pub const MAXIMIZE_WINDOW: u32 = 13;
pub const DRAG_EDGE: u32 = 14;

pub fn invalid() -> io::Error {
    io::Error::other("Invalid application stream")
}

pub fn number(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn put(writer: &mut impl Write, value: u32) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

pub fn identity(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

pub fn put_identity(writer: &mut impl Write, value: u64) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

pub fn count(reader: &mut impl Read, maximum: usize) -> io::Result<usize> {
    let n = number(reader)? as usize;

    if n > maximum {
        return Err(invalid());
    }
    Ok(n)
}

pub fn text(reader: &mut impl Read) -> io::Result<String> {
    let size = count(reader, MAX_TEXT)?;
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(io::Error::other)
}

pub fn put_text(writer: &mut impl Write, text: &str) -> io::Result<()> {
    if text.len() > MAX_TEXT {
        return Err(invalid());
    }
    put(writer, text.len() as u32)?;
    writer.write_all(text.as_bytes())
}

pub fn read_windows(reader: &mut impl Read) -> io::Result<Vec<AppWindow>> {
    let mut windows = Vec::new();

    for _ in 0..count(reader, MAX_WINDOWS)? {
        let window = AppWindow {
            owner: 0,
            minimized: false,
            maximized: false,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            dpi: 0,
            direct: false,
            id: identity(reader)?,
            application: text(reader)?,
            title: text(reader)?,
        };

        if window.id == 0
            || window.application.is_empty()
            || windows.iter().any(|w: &AppWindow| w.id == window.id)
        {
            return Err(invalid());
        }
        windows.push(window);
    }
    Ok(windows)
}

pub fn write_windows(writer: &mut impl Write, windows: &[AppWindow]) -> io::Result<()> {
    if windows.len() > MAX_WINDOWS {
        return Err(invalid());
    }
    put(writer, windows.len() as u32)?;
    for window in windows {
        put_identity(writer, window.id)?;
        put_text(writer, &window.application)?;
        put_text(writer, &window.title)?;
    }
    Ok(())
}

// The inventory contains at most 32 windows. Bit i belongs to window i.
pub fn write_states(writer: &mut impl Write, windows: &[AppWindow]) -> io::Result<()> {
    if windows.len() > MAX_WINDOWS { return Err(invalid()); }
    let flags = windows.iter().enumerate().fold(0, |mask, (i, window)| {
        mask | (u32::from(window.maximized) << i)
    });
    put(writer, flags)
}

pub fn read_states(reader: &mut impl Read, windows: &mut [AppWindow]) -> io::Result<()> {
    if windows.len() > MAX_WINDOWS { return Err(invalid()); }
    let flags = number(reader)?;
    for (i, window) in windows.iter_mut().enumerate() {
        window.maximized = flags & (1 << i) != 0;
    }
    Ok(())
}

pub fn write_desktop(writer: &mut impl Write, windows: &[AppWindow]) -> io::Result<()> {
    write_states(writer, windows)?;
    let mut minimized = 0;
    for (i, window) in windows.iter().enumerate() {
        put_identity(writer, window.owner)?;
        minimized |= u32::from(window.minimized) << i;
    }
    put(writer, minimized)
}

pub fn read_desktop(reader: &mut impl Read, windows: &mut [AppWindow]) -> io::Result<()> {
    read_states(reader, windows)?;
    for window in windows.iter_mut() {
        window.owner = identity(reader)?;
    }
    let minimized = number(reader)?;
    for (i, window) in windows.iter_mut().enumerate() {
        window.minimized = minimized & (1 << i) != 0;
    }
    Ok(())
}

pub fn write_geometry(writer: &mut impl Write, windows: &[AppWindow]) -> io::Result<()> {
    if windows.len() > MAX_WINDOWS {
        return Err(invalid());
    }
    let mut direct_mask = 0u32;
    for (i, w) in windows.iter().enumerate() {
        put(writer, w.x as u32)?;
        put(writer, w.y as u32)?;
        put(writer, w.width)?;
        put(writer, w.height)?;
        put(writer, w.dpi)?;
        direct_mask |= u32::from(w.direct) << i;
    }
    put(writer, direct_mask)
}

pub fn read_geometry(reader: &mut impl Read, windows: &mut [AppWindow]) -> io::Result<()> {
    if windows.len() > MAX_WINDOWS {
        return Err(invalid());
    }
    for w in windows.iter_mut() {
        w.x = number(reader)? as i32;
        w.y = number(reader)? as i32;
        w.width = number(reader)?;
        w.height = number(reader)?;
        w.dpi = number(reader)?;
    }
    let direct_mask = number(reader)?;
    for (i, w) in windows.iter_mut().enumerate() {
        w.direct = direct_mask & (1 << i) != 0;
    }
    Ok(())
}

/// The token resolves to a single existing file-transfer manifest. No host paths cross the wire.
#[derive(Debug, PartialEq)]
pub struct WindowDrop {
    pub id: u64,
    pub x: u32,
    pub y: u32,
    pub token: String,
}

pub fn write_drop(writer: &mut impl Write, drop: Option<&WindowDrop>) -> io::Result<()> {
    put_identity(writer, drop.map_or(0, |d| d.id))?;
    if let Some(d) = drop {
        put(writer, d.x)?;
        put(writer, d.y)?;
        put_text(writer, &d.token)?;
    }
    Ok(())
}

pub fn read_drop(reader: &mut impl Read) -> io::Result<Option<WindowDrop>> {
    let id = identity(reader)?;
    if id == 0 { return Ok(None); }
    let (x, y, token) = (number(reader)?, number(reader)?, text(reader)?);
    if x > 65535 || y > 65535 || !crate::wire::valid_token_id(&token) {
        return Err(invalid());
    }
    Ok(Some(WindowDrop { id, x, y, token }))
}

pub fn pixel_bytes(width: u32, height: u32) -> io::Result<usize> {
    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err(invalid());
    }
    Ok(width as usize * height as usize * 3)
}

/// Run lengths cannot exceed the declared pixel count; expansion is bounded to one 4096 x 2160 RGB frame.
pub fn read_frame(reader: &mut impl Read) -> io::Result<Frame> {
    let id = identity(reader)?;
    let width = number(reader)?;
    let height = number(reader)?;
    let size = pixel_bytes(width, height)?;
    let mut rgb = Vec::with_capacity(size);

    while rgb.len() < size {
        let n = number(reader)? as usize;

        if n == 0 || n > (size - rgb.len()) / 3 {
            return Err(invalid());
        }
        let mut pixel = [0; 3];
        reader.read_exact(&mut pixel)?;
        for _ in 0..n {
            rgb.extend_from_slice(&pixel);
        }
    }
    Ok(Frame {
        id,
        width,
        height,
        dpi: 96,
        rgb,
    })
}

pub fn write_frame(writer: &mut impl Write, frame: &Frame) -> io::Result<()> {
    if frame.rgb.len() != pixel_bytes(frame.width, frame.height)? {
        return Err(invalid());
    }
    put_identity(writer, frame.id)?;
    put(writer, frame.width)?;
    put(writer, frame.height)?;
    let mut start = 0;

    while start < frame.rgb.len() {
        let mut end = start + 3;

        while end < frame.rgb.len() && frame.rgb[start..start + 3] == frame.rgb[end..end + 3] {
            end += 3;
        }
        put(writer, ((end - start) / 3) as u32)?;
        writer.write_all(&frame.rgb[start..start + 3])?;
        start = end;
    }
    Ok(())
}

/// The private capture pipe copies one bounded RGB buffer, without a second
/// run-length encode/decode cycle inside Windows.
pub fn write_rgb(writer: &mut impl Write, frame: &Frame) -> io::Result<()> {
    if frame.rgb.len() != pixel_bytes(frame.width, frame.height)? {
        return Err(invalid());
    }
    put_identity(writer, frame.id)?;
    put(writer, frame.width)?;
    put(writer, frame.height)?;
    put(writer, frame.dpi)?;
    writer.write_all(&frame.rgb)
}

pub fn read_rgb(reader: &mut impl Read) -> io::Result<Frame> {
    let id = identity(reader)?;
    let width = number(reader)?;
    let height = number(reader)?;
    let dpi = number(reader)?;
    let mut rgb = vec![0; pixel_bytes(width, height)?];
    reader.read_exact(&mut rgb)?;
    Ok(Frame { id, width, height, dpi, rgb })
}

pub fn write_icons(writer: &mut impl Write, icons: &[AppIcon]) -> io::Result<()> {
    if icons.len() > MAX_WINDOWS {
        return Err(invalid());
    }
    put(writer, icons.len() as u32)?;
    for icon in icons {
        if icon.application.is_empty()
            || icon.width == 0
            || icon.height == 0
            || icon.width > MAX_ICON_EDGE
            || icon.height > MAX_ICON_EDGE
            || icon.rgba.len() != (icon.width as usize * icon.height as usize * 4)
        {
            return Err(invalid());
        }
        put_text(writer, &icon.application)?;
        put(writer, icon.width)?;
        put(writer, icon.height)?;
        writer.write_all(&icon.rgba)?;
    }
    Ok(())
}

pub fn read_icons(reader: &mut impl Read) -> io::Result<Vec<AppIcon>> {
    let n = count(reader, MAX_WINDOWS)?;
    let mut icons = Vec::with_capacity(n);
    for _ in 0..n {
        let application = text(reader)?;
        let width = number(reader)?;
        let height = number(reader)?;
        if application.is_empty()
            || width == 0
            || height == 0
            || width > MAX_ICON_EDGE
            || height > MAX_ICON_EDGE
        {
            return Err(invalid());
        }
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        reader.read_exact(&mut rgba)?;
        icons.push(AppIcon {
            application,
            width,
            height,
            rgba,
        });
    }
    Ok(icons)
}

pub fn write_strip_update(
    writer: &mut impl Write,
    frame: &Frame,
    y: u32,
    rows: u32,
) -> io::Result<()> {
    let row_bytes = frame.width as usize * 3;
    if frame.rgb.len() != pixel_bytes(frame.width, frame.height)?
        || rows == 0
        || y.checked_add(rows).is_none_or(|end| end > frame.height)
    {
        return Err(invalid());
    }
    put(writer, 2)?;
    put_identity(writer, frame.id)?;
    put(writer, frame.width)?;
    put(writer, frame.height)?;
    put(writer, frame.dpi)?;
    put(writer, y)?;
    put(writer, rows)?;
    let start = y as usize * row_bytes;
    let end = (y + rows) as usize * row_bytes;
    writer.write_all(&frame.rgb[start..end])
}

pub fn read_update_v2(reader: &mut impl Read) -> io::Result<FrameUpdate> {
    match number(reader)? {
        0 => read_rgb(reader).map(FrameUpdate::Full),
        1 => {
            let dpi = number(reader)?;
            Ok(FrameUpdate::Full(Frame {
                dpi,
                ..read_frame(reader)?
            }))
        }
        2 => {
            let id = identity(reader)?;
            let width = number(reader)?;
            let height = number(reader)?;
            let dpi = number(reader)?;
            let _ = pixel_bytes(width, height)?;
            let y = number(reader)?;
            let rows = number(reader)?;
            if rows == 0 || y.checked_add(rows).is_none_or(|end| end > height) {
                return Err(invalid());
            }
            let mut rgb = vec![0u8; rows as usize * width as usize * 3];
            reader.read_exact(&mut rgb)?;
            Ok(FrameUpdate::Strip {
                id,
                width,
                height,
                dpi,
                y,
                rows,
                rgb,
            })
        }
        _ => Err(invalid()),
    }
}

/// Sample adjacent pixels to avoid encoding photos as 7-byte single-pixel runs.
pub fn write_update(writer: &mut impl Write, frame: &Frame) -> io::Result<()> {
    let step = (frame.rgb.len() / (3 * 128)).max(1) * 3;
    let samples = frame.rgb.windows(6).step_by(step).take(128);
    let count = samples.len();
    if count > 0 && samples.filter(|p| p[..3] == p[3..]).count() * 4 >= count * 3 {
        put(writer, 1)?;
        put(writer, frame.dpi)?;
        write_frame(writer, frame)
    } else {
        put(writer, 0)?;
        write_rgb(writer, frame)
    }
}

pub fn read_update(reader: &mut impl Read) -> io::Result<Frame> {
    match number(reader)? {
        0 => read_rgb(reader),
        1 => {
            let dpi = number(reader)?;
            Ok(Frame { dpi, ..read_frame(reader)? })
        }
        _ => Err(invalid()),
    }
}

pub fn valid_input(input: &Input) -> bool {
    match input.kind {
        POINTER => input.a <= 65535 && input.b <= 65535,
        BUTTON_DOWN | BUTTON_UP => matches!(input.a, 1..=3),
        KEY_DOWN | KEY_UP => input.a > 0 && input.a < 256,
        TEXT => char::from_u32(input.a).is_some(),
        RELEASE => true,
        CLOSE_WINDOW | RESTORE_WINDOW | MAXIMIZE_WINDOW | DRAG_EDGE => {
            input.id != 0 && input.a == 0 && input.b == 0
        }
        WHEEL => input.a <= 1 && (1..=10).contains(&input.b),
        RESIZE => (100..=MAX_WIDTH).contains(&input.a) && (100..=MAX_HEIGHT).contains(&input.b),
        SCALE => (1..=1000).contains(&input.a) && (1..=1000).contains(&input.b),
        _ => false,
    }
}

/// Compress motion and resize events without reordering clicks, keys or state transitions.
pub fn queue_input(queue: &mut Vec<Input>, input: Input) {
    if input.kind == RESIZE {
        if let Some(prev) = queue
            .iter_mut()
            .rev()
            .take_while(|e| {
                e.id != input.id || !matches!(e.kind, RESTORE_WINDOW | MAXIMIZE_WINDOW)
            })
            .find(|e| e.id == input.id && e.kind == RESIZE)
        {
            *prev = input;
            return;
        }
    }
    if let Some(last) = queue.last_mut().filter(|e| e.id == input.id && e.kind == input.kind) {
        match input.kind {
            POINTER | RESIZE | CLOSE_WINDOW => { *last = input; return; }
            WHEEL if input.a == last.a => {
                last.b = last.b.saturating_add(input.b).min(10);
                return;
            }
            _ => {}
        }
    }
    if queue.len() >= MAX_INPUT {
        queue.clear();
        queue.push(Input { id: input.id, kind: RELEASE, a: 0, b: 0 });
        if input.kind != CLOSE_WINDOW {
            return;
        }
    }
    queue.push(input);
}

pub fn read_inputs(reader: &mut impl Read) -> io::Result<Vec<Input>> {
    let mut inputs = Vec::new();

    for _ in 0..count(reader, MAX_INPUT)? {
        let input = Input {
            id: identity(reader)?,
            kind: number(reader)?,
            a: number(reader)?,
            b: number(reader)?,
        };

        if !valid_input(&input) {
            return Err(invalid());
        }
        inputs.push(input);
    }
    Ok(inputs)
}

pub fn write_inputs(writer: &mut impl Write, inputs: &[Input]) -> io::Result<()> {
    if inputs.len() > MAX_INPUT {
        return Err(invalid());
    }
    put(writer, inputs.len() as u32)?;
    for input in inputs {
        if !valid_input(input) {
            return Err(invalid());
        }
        put_identity(writer, input.id)?;
        put(writer, input.kind)?;
        put(writer, input.a)?;
        put(writer, input.b)?;
    }
    Ok(())
}

#[cfg(test)]
mod guest_protocol_tests {
    use super::*;

    #[test]
    fn window_and_input_round_trip() {
        let windows = vec![AppWindow {
            owner: 0, minimized: false,
            maximized: false,
            x: 0, y: 0, width: 0, height: 0, dpi: 0, direct: false,
            id: 42,
            application: "C:\\Test.exe".into(),
            title: "Fixture".into(),
        }];
        let mut bytes = Vec::new();
        write_windows(&mut bytes, &windows).unwrap();
        let mut restored = read_windows(&mut bytes.as_slice()).unwrap();
        assert_eq!(restored, windows);
        let mut expanded = windows.clone();
        expanded[0].maximized = true;
        bytes.clear();
        write_states(&mut bytes, &expanded).unwrap();
        read_states(&mut bytes.as_slice(), &mut restored).unwrap();
        assert_eq!(restored, expanded);
        expanded[0].owner = 12;
        expanded[0].minimized = true;
        bytes.clear();
        write_desktop(&mut bytes, &expanded).unwrap();
        read_desktop(&mut bytes.as_slice(), &mut restored).unwrap();
        assert_eq!(restored, expanded);
        let input = Input {
            id: 42,
            kind: POINTER,
            a: 10,
            b: 20,
        };
        bytes.clear();
        write_inputs(&mut bytes, &[input]).unwrap();
        let restored = read_inputs(&mut bytes.as_slice()).unwrap();
        assert_eq!((restored[0].a, restored[0].b), (10, 20));
    }

    #[test]
    fn targeted_drop_validates_coordinates_and_token() {
        let mut d = WindowDrop { id: 42, x: 65535, y: 0, token: "f".repeat(32) };
        let roundtrip = |drop: Option<&WindowDrop>| {
            let mut buf = Vec::new();
            write_drop(&mut buf, drop).unwrap();
            read_drop(&mut &buf[..])
        };
        assert_eq!(roundtrip(None).unwrap(), None);
        assert_eq!(roundtrip(Some(&d)).unwrap().as_ref(), Some(&d));
        d.y = 65536;
        assert!(roundtrip(Some(&d)).is_err());
        d.y = 5;
        d.token = "/tmp/path".into();
        assert!(roundtrip(Some(&d)).is_err());
    }

    #[test]
    fn stream_picks_a_bounded_encoding_and_preserves_dpi() {
        for (tag, rgb) in [(1, vec![17; 300]), (0, (0..300).map(|i| i as u8).collect())] {
            let frame = Frame { id: 42, width: 10, height: 10, dpi: 144, rgb };
            let mut bytes = Vec::new();
            write_update(&mut bytes, &frame).unwrap();
            assert_eq!(bytes[0], tag);
            let read = read_update(&mut &bytes[..]).unwrap();
            assert_eq!(read.rgb, frame.rgb);
            assert_eq!((read.id, read.width, read.height, read.dpi), (42, 10, 10, 144));
            bytes.pop();
            assert!(read_update(&mut &bytes[..]).is_err());
        }
        assert!(read_update(&mut &2u32.to_le_bytes()[..]).is_err());
    }

    #[test]
    fn input_coalescing_respects_order_and_preserves_close_at_capacity() {
        let mut q = Vec::new();
        for a in 100..500 {
            queue_input(&mut q, Input { id: 1, kind: RESIZE, a, b: 400 });
        }
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].a, 499);
        for id in 1..MAX_INPUT {
            queue_input(&mut q, Input { id: id as u64, kind: BUTTON_UP, a: 1, b: 0 });
        }
        let close = Input { id: 2, kind: CLOSE_WINDOW, a: 0, b: 0 };
        assert!(valid_input(&close));
        assert!(!valid_input(&Input { id: 0, ..close.clone() }));
        queue_input(&mut q, close);
        assert_eq!((q[0].kind, q[1].kind, q[1].id), (RELEASE, CLOSE_WINDOW, 2));

        // Interleaved RESIZE and POINTER events coalesce to one RESIZE per window,
        // while preserving RESTORE_WINDOW ordering boundaries.
        let mut rq = Vec::new();
        queue_input(&mut rq, Input { id: 7, kind: RESIZE, a: 820, b: 520 });
        queue_input(&mut rq, Input { id: 7, kind: POINTER, a: 100, b: 200 });
        queue_input(&mut rq, Input { id: 7, kind: RESIZE, a: 1024, b: 739 });
        assert_eq!(rq.len(), 2);
        assert_eq!((rq[0].kind, rq[0].a, rq[0].b), (RESIZE, 1024, 739));
        assert_eq!(rq[1].kind, POINTER);
        queue_input(&mut rq, Input { id: 7, kind: RESTORE_WINDOW, a: 0, b: 0 });
        queue_input(&mut rq, Input { id: 7, kind: RESIZE, a: 900, b: 600 });
        assert_eq!(rq.len(), 4);
        assert_eq!((rq[3].kind, rq[3].a, rq[3].b), (RESIZE, 900, 600));
    }
}
