//! Module: lightning.transfers.wire
//! Purpose: Share bounded framing between the Rust host and Windows transfer helper.
//! Created: 2026-10-08
//! Architecture: Capability-token authentication; file contents never become paths.
use std::io::{self, Read, Write};

pub const MAGIC: [u8; 4] = *b"QLF1";
pub const TOKEN_BYTES: usize = 32;
/// One file can use the existing bounded inbox, including game archives over 1 GiB.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// A fixed heap buffer avoids per-packet control framing and small Windows I/O calls.
#[cfg(any(windows, test))]
pub const COPY_BUFFER_BYTES: usize = 256 * 1024;
pub const MAX_NAME_BYTES: usize = 240;
pub const LIST: u8 = 1;
pub const GET: u8 = 2;
pub const ACK: u8 = 3;
pub const PUT: u8 = 4;
pub const DRAG_POLL: u8 = 10;
pub const DRAG_EXPORT: u8 = 11;
pub const COORDINATE_MAX: u64 = 65535;
pub const SUCCESS: u8 = 0;
pub const FAILURE: u8 = 1;
pub const IO_SECONDS: u64 = 30;
pub const MAX_QUEUE_FILES: u64 = 128;

pub fn fail(message: &str) -> io::Error {
    io::Error::other(message)
}
pub fn u64_read(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; size_of::<u64>()];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}
pub fn u64_write(writer: &mut impl Write, value: u64) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}
pub fn text_read(reader: &mut impl Read) -> io::Result<String> {
    let size = u64_read(reader)?;

    if size > MAX_NAME_BYTES as u64 {
        return Err(fail("Name too long"));
    }
    let mut bytes = vec![0; size as usize];
    reader.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(io::Error::other)
}
pub fn text_write(writer: &mut impl Write, text: &str) -> io::Result<()> {
    if text.len() > MAX_NAME_BYTES {
        return Err(fail("Name too long"));
    }
    u64_write(writer, text.len() as u64)?;
    writer.write_all(text.as_bytes())
}

pub fn filename(name: &str) -> io::Result<()> {
    if name.is_empty()
        || name.len() > MAX_NAME_BYTES
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:<>\"|?*".contains(c))
    {
        return Err(fail("Unsafe filename"));
    }
    let stem = name.split('.').next().unwrap().to_ascii_uppercase();

    if [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ]
    .contains(&stem.as_str())
    {
        return Err(fail("Reserved Windows filename"));
    }
    Ok(())
}

#[cfg(any(windows, test))]
pub fn authenticate(writer: &mut impl Write, token: &str, operation: u8) -> io::Result<()> {
    if token.len() != TOKEN_BYTES {
        return Err(fail("Invalid transfer token"));
    }
    writer.write_all(&MAGIC)?;
    writer.write_all(token.as_bytes())?;
    writer.write_all(&[operation])
}
#[cfg(any(windows, test))]
pub fn check_status(reader: &mut impl Read) -> io::Result<()> {
    let mut status = [0];
    reader.read_exact(&mut status)?;
    match status[0] {
        SUCCESS => Ok(()),
        FAILURE => Err(fail("Transfer rejected by the host")),
        _ => Err(fail("Unknown transfer response")),
    }
}

pub fn receive_file(reader: &mut impl Read, writer: &mut impl Write, size: u64) -> io::Result<()> {
    if size > MAX_FILE_BYTES {
        return Err(fail("File exceeds the 8 GiB transfer limit"));
    }
    #[cfg(not(windows))]
    {
        // Preserve the standard library's host File/Socket copy specializations.
        if io::copy(&mut reader.take(size), writer)? != size {
            return Err(fail("Transfer interrupted"));
        }
    }
    #[cfg(windows)]
    {
        let mut remaining = size;
        let mut buffer = vec![0; COPY_BUFFER_BYTES];

        while remaining != 0 {
            let wanted = remaining.min(buffer.len() as u64) as usize;
            let received = match reader.read(&mut buffer[..wanted]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };

            if received == 0 {
                return Err(fail("Transfer interrupted"));
            }
            writer.write_all(&buffer[..received])?;
            remaining -= received as u64;
        }
    }

    Ok(())
}

#[cfg(test)]
mod bulk_tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn clipboard_framing_distinguishes_poll_clear_and_multiline_text() {
        let mut frame = Vec::new();
        for value in [None, Some(""), Some("Résumé 🌈\n第二行\n")] {
            clipboard_write(&mut frame, value).unwrap();
        }
        let mut input = frame.as_slice();
        for value in [None, Some(""), Some("Résumé 🌈\n第二行\n")] {
            assert_eq!(clipboard_read(&mut input).unwrap().as_deref(), value);
        }
        assert!(input.is_empty());
    }

    #[test]
    fn exact_binary_copy_keeps_following_protocol_bytes() {
        let size = COPY_BUFFER_BYTES * 2 + 13;
        let source: Vec<_> = (0..size + 1).map(|index| (index % 251) as u8).collect();
        let mut reader = Cursor::new(source.clone());
        let mut destination = Vec::new();
        receive_file(&mut reader, &mut destination, size as u64).unwrap();
        assert_eq!(destination, source[..size]);
        assert_eq!(reader.position(), size as u64);
    }

    #[test]
    fn interruption_and_oversize_never_report_success() {
        let mut destination = Vec::new();
        assert!(receive_file(&mut &b"partial"[..], &mut destination, 8).is_err());
        assert!(receive_file(&mut io::empty(), &mut destination, MAX_FILE_BYTES + 1).is_err());
    }

    #[test]
    fn multi_gib_stream_is_bounded_without_allocating_the_payload() {
        const LEGACY_LIMIT: u64 = 1024 * 1024 * 1024;
        const LARGE_FIXTURE_BYTES: u64 = LEGACY_LIMIT + COPY_BUFFER_BYTES as u64;
        let mut source = io::repeat(0xa7);
        receive_file(&mut source, &mut io::sink(), LARGE_FIXTURE_BYTES).unwrap();
    }
}

/// Reuse the authenticated, loopback-only transfer connection for clipboard text.
pub const CLIPBOARD_SYNC: u8 = 12;
// Operation 12 predates clear notifications. Preserve its zero-length poll.
pub const CLIPBOARD_SYNC_WITH_CLEAR: u8 = 13;
const EMPTY_CLIPBOARD_TEXT: u64 = u64::MAX;
pub const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardVersion {
    pub epoch: String,
    pub revision: u64,
}

impl ClipboardVersion {
    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let epoch = text_read(reader)?;
        let revision = u64_read(reader)?;
        let version = Self { epoch, revision };

        if !version.valid() {
            return Err(fail("Invalid clipboard session identifier"));
        }

        Ok(version)
    }

    pub fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        if !self.valid() {
            return Err(fail("Invalid clipboard session identifier"));
        }
        text_write(writer, &self.epoch)?;
        u64_write(writer, self.revision)
    }

    fn valid(&self) -> bool {
        const UUID_LENGTH: usize = 36;

        (self.epoch.is_empty() && self.revision == 0)
            || (self.revision != 0
                && self.epoch.len() == UUID_LENGTH
                && self.epoch.bytes().enumerate().all(|(index, value)| {
                    if matches!(index, 8 | 13 | 18 | 23) {
                        value == b'-'
                    } else {
                        value.is_ascii_hexdigit()
                    }
                }))
    }
}

pub fn valid_clipboard_text(text: &str) -> bool {
    text.len() <= MAX_CLIPBOARD_BYTES && !text.contains('\0')
}

pub fn clipboard_read(reader: &mut impl Read) -> io::Result<Option<String>> {
    let size = u64_read(reader)?;

    if size == 0 {
        return Ok(None);
    }
    if size == EMPTY_CLIPBOARD_TEXT {
        return Ok(Some(String::new()));
    }
    if size > MAX_CLIPBOARD_BYTES as u64 {
        return Err(fail("Clipboard text exceeds its size limit"));
    }
    let mut payload = vec![0; size as usize];
    reader.read_exact(&mut payload)?;
    let text = String::from_utf8(payload).map_err(io::Error::other)?;

    if !valid_clipboard_text(&text) {
        return Err(fail("Invalid clipboard text"));
    }

    Ok(Some(text))
}

pub fn clipboard_write(writer: &mut impl Write, text: Option<&str>) -> io::Result<()> {
    match text {
        None => u64_write(writer, 0),
        Some("") => u64_write(writer, EMPTY_CLIPBOARD_TEXT),
        Some(text) if valid_clipboard_text(text) => {
            u64_write(writer, text.len() as u64)?;
            writer.write_all(text.as_bytes())
        }
        Some(_) => Err(fail("Invalid clipboard text")),
    }
}

/// A successful reply always names the current session. Status remains the
/// existing wire success/failure byte, sent before this complete reply.
pub struct ClipboardReply {
    pub version: ClipboardVersion,
    pub waiting: bool,
    pub accepted: bool,
    pub text: Option<String>,
}

impl ClipboardReply {
    #[cfg(any(windows, test))]
    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let version = ClipboardVersion::read(reader)?;
        let mut flags = [0; 2];
        reader.read_exact(&mut flags)?;
        let text = clipboard_read(reader)?;

        if version.epoch.is_empty()
            || flags.iter().any(|flag| *flag > 1)
            || (flags != [0, 0] && text.is_some())
            || flags == [1, 1]
        {
            return Err(fail("Invalid clipboard response"));
        }

        Ok(Self {
            version,
            waiting: flags[0] != 0,
            accepted: flags[1] != 0,
            text,
        })
    }

    #[cfg(any(not(windows), test))]
    pub fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        self.version.write(writer)?;
        writer.write_all(&[self.waiting as u8, self.accepted as u8])?;
        clipboard_write(writer, self.text.as_deref())
    }
}

pub const CLIPBOARD_SYNC_FORMATS: u8 = 14;
pub const CLIPBOARD_SYNC_FILES: u8 = 15;
pub const CLIPBOARD_GET_FILE: u8 = 16;
pub const MAX_CLIPBOARD_HTML_BYTES: usize = 1024 * 1024;
pub const MAX_CLIPBOARD_PNG_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_CLIPBOARD_IMAGE_DIMENSION: u32 = 32768;
pub const MAX_CLIPBOARD_PIXELS: usize = 128 * 1024 * 1024;
pub const MAX_CLIPBOARD_FILES: usize = 4096;
pub const MAX_CLIPBOARD_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_CLIPBOARD_PATH_BYTES: usize = 1024;
pub const MAX_CLIPBOARD_DEPTH: usize = 32;

pub fn relative_path(path: &str) -> io::Result<()> {
    if path.is_empty()
        || path.len() > MAX_CLIPBOARD_PATH_BYTES
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
    {
        return Err(fail("Unsafe relative path"));
    }
    let mut segments = 0usize;
    for segment in path.split('/') {
        segments += 1;
        if segments > MAX_CLIPBOARD_DEPTH {
            return Err(fail("Path nesting exceeds limit"));
        }
        filename(segment)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardFile {
    pub id: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub size: u64,
}

pub fn valid_image_dimensions(width: u32, height: u32) -> bool {
    (1..=MAX_CLIPBOARD_IMAGE_DIMENSION).contains(&width)
        && (1..=MAX_CLIPBOARD_IMAGE_DIMENSION).contains(&height)
        && u64::from(width) * u64::from(height) <= MAX_CLIPBOARD_PIXELS as u64
}

pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() > MAX_CLIPBOARD_PNG_BYTES
        || png.len() < 33
        || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
    {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    valid_image_dimensions(width, height).then_some((width, height))
}

/// Encoded photo bytes may travel from guest to host when its WIC codec is
/// unavailable. Only recognized raster/container signatures are accepted.
pub fn valid_encoded_photo(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_CLIPBOARD_PNG_BYTES {
        return false;
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        if !(16..=bytes.len()).contains(&size) {
            return false;
        }
        let brands = bytes[8..size].chunks_exact(4);
        return brands.enumerate().any(|(index, brand)| {
            index != 1
                && matches!(
                    brand,
                    b"avif"
                        | b"avis"
                        | b"heic"
                        | b"heix"
                        | b"hevc"
                        | b"hevx"
                        | b"heim"
                        | b"heis"
                        | b"mif1"
                        | b"msf1"
                        | b"crx "
                )
        });
    }
    bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.starts_with(b"BM")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"II*\0")
        || bytes.starts_with(b"MM\0*")
        || bytes.starts_with(b"II+\0")
        || bytes.starts_with(b"MM\0+")
        || bytes.starts_with(b"IIRO")
        || bytes.starts_with(b"IIRS")
        || bytes.starts_with(b"IIU\0")
        || bytes.starts_with(b"FUJIFILMCCD-RAW ")
        || bytes.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n")
        || bytes.starts_with(&[0xff, 0x4f, 0xff, 0x51])
        || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
        || bytes.starts_with(&[0xff, 0x0a])
        || bytes.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct ClipboardBundle {
    pub text: Option<String>,
    pub html: Option<String>,
    pub png: Option<Vec<u8>>,
    pub encoded_photo: Option<Vec<u8>>,
    pub files: Vec<ClipboardFile>,
}

impl ClipboardBundle {
    pub fn validate(&self) -> io::Result<()> {
        if self.text.is_none()
            && self.html.is_none()
            && self.png.is_none()
            && self.encoded_photo.is_none()
            && self.files.is_empty()
        {
            return Err(fail("Missing clipboard formats"));
        }
        if self.png.is_some() && self.encoded_photo.is_some()
            || self
                .encoded_photo
                .as_deref()
                .is_some_and(|p| !valid_encoded_photo(p))
            || self
                .text
                .as_deref()
                .is_some_and(|s| !valid_clipboard_text(s))
            || self
                .html
                .as_deref()
                .is_some_and(|s| s.len() > MAX_CLIPBOARD_HTML_BYTES || s.contains('\0'))
            || self
                .png
                .as_deref()
                .is_some_and(|p| png_dimensions(p).is_none())
            || self.files.len() > MAX_CLIPBOARD_FILES
        {
            return Err(fail("Invalid clipboard format payload"));
        }
        let mut total_bytes = 0u64;
        for entry in &self.files {
            relative_path(&entry.relative_path)?;
            if entry.is_dir {
                if !entry.id.is_empty() || entry.size != 0 {
                    return Err(fail("Invalid clipboard directory entry"));
                }
            } else {
                if entry.id.len() != TOKEN_BYTES
                    || !entry.id.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(fail("Invalid clipboard file identity"));
                }
                total_bytes = total_bytes
                    .checked_add(entry.size)
                    .ok_or_else(|| fail("Clipboard file total exceeds limit"))?;
                if total_bytes > MAX_CLIPBOARD_TOTAL_BYTES {
                    return Err(fail("Clipboard file total exceeds limit"));
                }
            }
        }
        Ok(())
    }
}

fn clipboard_part(reader: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let size = u64_read(reader)?;
    if size > limit as u64 {
        return Err(fail("Clipboard format exceeds its size limit"));
    }
    let mut data = vec![0; size as usize];
    reader.read_exact(&mut data)?;
    Ok(data)
}

pub fn clipboard_bundle_read(reader: &mut impl Read) -> io::Result<Option<ClipboardBundle>> {
    let mut mask = [0];
    reader.read_exact(&mut mask)?;
    if mask[0] == 0 {
        return Ok(None);
    }
    if mask[0] & !31 != 0 || mask[0] & 12 == 12 {
        return Err(fail("Unknown clipboard format bits"));
    }
    let mut bundle = ClipboardBundle::default();
    if mask[0] & 1 != 0 {
        bundle.text = Some(
            String::from_utf8(clipboard_part(reader, MAX_CLIPBOARD_BYTES)?)
                .map_err(io::Error::other)?,
        );
    }
    if mask[0] & 2 != 0 {
        bundle.html = Some(
            String::from_utf8(clipboard_part(reader, MAX_CLIPBOARD_HTML_BYTES)?)
                .map_err(io::Error::other)?,
        );
    }
    if mask[0] & 4 != 0 {
        bundle.png = Some(clipboard_part(reader, MAX_CLIPBOARD_PNG_BYTES)?);
    }
    if mask[0] & 8 != 0 {
        bundle.encoded_photo = Some(clipboard_part(reader, MAX_CLIPBOARD_PNG_BYTES)?);
    }
    if mask[0] & 16 != 0 {
        let count = u64_read(reader)?;
        if count == 0 || count > MAX_CLIPBOARD_FILES as u64 {
            return Err(fail("Clipboard file count exceeds limit"));
        }
        let mut files = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let mut kind = [0u8; 1];
            reader.read_exact(&mut kind)?;
            let is_dir = match kind[0] {
                0 => false,
                1 => true,
                _ => return Err(fail("Unknown clipboard file entry kind")),
            };
            let id = text_read(reader)?;
            let rel = String::from_utf8(clipboard_part(reader, MAX_CLIPBOARD_PATH_BYTES)?)
                .map_err(io::Error::other)?;
            let size = u64_read(reader)?;
            files.push(ClipboardFile {
                id,
                relative_path: rel,
                is_dir,
                size,
            });
        }
        bundle.files = files;
    }
    bundle.validate()?;
    Ok(Some(bundle))
}

pub fn clipboard_bundle_write(
    writer: &mut impl Write,
    bundle: Option<&ClipboardBundle>,
) -> io::Result<()> {
    let Some(bundle) = bundle else {
        return writer.write_all(&[0]);
    };
    bundle.validate()?;
    let parts = [
        bundle.text.as_deref().map(str::as_bytes),
        bundle.html.as_deref().map(str::as_bytes),
        bundle.png.as_deref(),
        bundle.encoded_photo.as_deref(),
    ];
    let has_files = !bundle.files.is_empty();
    let mask = u8::from(parts[0].is_some())
        | (u8::from(parts[1].is_some()) << 1)
        | (u8::from(parts[2].is_some()) << 2)
        | (u8::from(parts[3].is_some()) << 3)
        | (u8::from(has_files) << 4);
    writer.write_all(&[mask])?;
    for part in parts.into_iter().flatten() {
        u64_write(writer, part.len() as u64)?;
        writer.write_all(part)?;
    }
    if has_files {
        u64_write(writer, bundle.files.len() as u64)?;
        for entry in &bundle.files {
            writer.write_all(&[u8::from(entry.is_dir)])?;
            text_write(writer, &entry.id)?;
            u64_write(writer, entry.relative_path.len() as u64)?;
            writer.write_all(entry.relative_path.as_bytes())?;
            u64_write(writer, entry.size)?;
        }
    }
    Ok(())
}

pub struct ClipboardBundleReply {
    pub version: ClipboardVersion,
    pub waiting: bool,
    pub accepted: bool,
    pub bundle: Option<ClipboardBundle>,
}

impl ClipboardBundleReply {
    #[cfg(any(windows, test))]
    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let version = ClipboardVersion::read(reader)?;
        let mut flags = [0; 2];
        reader.read_exact(&mut flags)?;
        let bundle = clipboard_bundle_read(reader)?;
        if version.epoch.is_empty()
            || !matches!(flags, [0, 0] | [1, 0] | [0, 1])
            || flags != [0, 0] && bundle.is_some()
            || bundle.as_ref().is_some_and(|b| b.encoded_photo.is_some())
        {
            return Err(fail("Invalid clipboard reply"));
        }
        Ok(Self {
            version,
            waiting: flags[0] == 1,
            accepted: flags[1] == 1,
            bundle,
        })
    }

    #[cfg(any(not(windows), test))]
    pub fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        self.version.write(writer)?;
        writer.write_all(&[self.waiting as u8, self.accepted as u8])?;
        clipboard_bundle_write(writer, self.bundle.as_ref())
    }
}

#[cfg(test)]
mod clipboard_format_tests {
    use super::*;
    #[test]
    fn preserves_html_fallback_in_one_revision_and_rejects_oversized_lengths() {
        let rich = ClipboardBundle {
            text: Some("crème 🌈".into()),
            html: Some("<b>crème 🌈</b>".into()),
            png: None,
            encoded_photo: None,
            files: Vec::new(),
        };
        let mut frame = Vec::new();
        clipboard_bundle_write(&mut frame, Some(&rich)).unwrap();
        assert_eq!(frame[0], 3);
        assert_eq!(
            clipboard_bundle_read(&mut frame.as_slice()).unwrap(),
            Some(rich)
        );
        let mut large = vec![4];
        large.extend_from_slice(&(MAX_CLIPBOARD_PNG_BYTES as u64 + 1).to_le_bytes());
        assert!(clipboard_bundle_read(&mut large.as_slice()).is_err());
        assert!(clipboard_bundle_read(&mut &[8][..]).is_err());

        let with_files = ClipboardBundle {
            files: vec![
                ClipboardFile {
                    id: String::new(),
                    relative_path: "Photos".into(),
                    is_dir: true,
                    size: 0,
                },
                ClipboardFile {
                    id: "0123456789abcdef0123456789abcdef".into(),
                    relative_path: "Photos/cat.jpg".into(),
                    is_dir: false,
                    size: 4096,
                },
            ],
            ..Default::default()
        };
        let mut framed_files = Vec::new();
        clipboard_bundle_write(&mut framed_files, Some(&with_files)).unwrap();
        assert_eq!(framed_files[0], 16);
        assert_eq!(
            clipboard_bundle_read(&mut framed_files.as_slice()).unwrap(),
            Some(with_files)
        );
        assert!(relative_path("../escape.txt").is_err());
        assert!(relative_path("a/CON/b.txt").is_err());
        assert!(relative_path("Photos/nested/file.png").is_ok());
    }
}
