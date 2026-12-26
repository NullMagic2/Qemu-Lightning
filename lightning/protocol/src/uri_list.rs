//! Module: lightning.protocol.uri_list
//! Purpose: Pure-Rust RFC 2483 `text/uri-list` and `x-special/gnome-copied-files` parsing and formatting.
//! Created: 2026-12-24
//! Architecture: Rejects non-local hosts, NUL bytes, oversized payloads, and malformed percent escapes.
use std::path::{Path, PathBuf};

pub const MAX_URI_LIST_BYTES: usize = 262_144;

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_nibble(*bytes.get(i + 1)?)?;
            let lo = hex_nibble(*bytes.get(i + 2)?)?;
            let decoded = (hi << 4) | lo;
            if decoded == 0 {
                return None;
            }
            out.push(decoded);
            i += 3;
        } else {
            if bytes[i] == 0 {
                return None;
            }
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

fn strip_local_file_scheme(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let rest = trimmed.strip_prefix("file://")?;
    if let Some(tail) = rest.strip_prefix('/') {
        return Some(format!("/{tail}"));
    }
    let slash = rest.find('/')?;
    if rest[..slash].eq_ignore_ascii_case("localhost") {
        return Some(rest[slash..].to_owned());
    }
    None
}

/// Parse one local `file://` URI into a POSIX absolute path.
pub fn parse_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = strip_local_file_scheme(uri)?;
    let decoded = percent_decode(&rest)?;
    let path_str = String::from_utf8(decoded).ok()?;
    if !path_str.starts_with('/') {
        return None;
    }
    Some(PathBuf::from(path_str))
}

/// Parse an RFC 2483 `text/uri-list` payload into local filesystem paths.
/// Comment lines (`#...`) and blank lines are ignored; returns `None` if any
/// non-comment URI is not a valid local `file://` URI.
pub fn parse_uri_list(text: &str) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        paths.push(parse_file_uri(line)?);
    }
    Some(paths)
}

/// Parse clipboard `text/uri-list` or `x-special/gnome-copied-files` bytes into
/// bounded local UTF-8 POSIX paths. Invalid individual URIs are skipped so a
/// clipboard batch containing mixed entries keeps valid local paths (matching
/// GTK's `gd_files_received` contract), while NUL bytes, oversized payloads, or
/// an invalid `gnome-copied-files` header yield an empty list.
pub fn parse_clipboard_file_uris(
    raw: &[u8],
    gnome_copied_files: bool,
    max_files: usize,
) -> Vec<String> {
    if raw.is_empty() || raw.len() >= MAX_URI_LIST_BYTES || raw.contains(&0) {
        return Vec::new();
    }
    let Ok(text) = std::str::from_utf8(raw) else {
        return Vec::new();
    };
    let body = if gnome_copied_files {
        let Some((head, tail)) = text.split_once('\n') else {
            return Vec::new();
        };
        let action = head.trim_end_matches('\r');
        if action != "copy" && action != "cut" {
            return Vec::new();
        }
        tail
    } else {
        text
    };
    let mut out = Vec::new();
    for raw_line in body.split('\n') {
        if out.len() >= max_files {
            break;
        }
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(path) = parse_file_uri(line) {
            if let Some(s) = path.to_str() {
                if !s.is_empty() {
                    out.push(s.to_owned());
                }
            }
        }
    }
    out
}

fn push_encoded_file_uri(out: &mut String, path: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if !path.starts_with('/') || path.contains('\0') {
        return false;
    }
    out.push_str("file://");
    for &byte in path.as_bytes() {
        let unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    true
}

/// Format absolute paths into an RFC 2483 `\r\n`-terminated `text/uri-list` payload.
pub fn format_uri_list(paths: &[impl AsRef<Path>]) -> Option<String> {
    let mut out = String::new();
    for path in paths {
        let text = path.as_ref().to_str()?;
        if !push_encoded_file_uri(&mut out, text) {
            return None;
        }
        out.push_str("\r\n");
    }
    Some(out)
}

/// Format NUL-delimited POSIX paths (QEMU `QEMU_CLIPBOARD_TYPE_FILES` layout) into
/// either `x-special/gnome-copied-files` (`copy\nfile://...\n...`) or RFC 2483
/// `text/uri-list` (`file://...\r\n...`).
pub fn format_clipboard_file_uris(nul_paths: &[u8], gnome_copied_files: bool) -> Option<String> {
    let mut paths = Vec::new();
    let mut cursor = nul_paths;
    while !cursor.is_empty() {
        let Some(nul) = cursor.iter().position(|&b| b == 0) else {
            break;
        };
        if nul > 0 {
            if let Ok(path) = std::str::from_utf8(&cursor[..nul]) {
                if path.starts_with('/') {
                    paths.push(path);
                }
            }
        }
        cursor = &cursor[nul + 1..];
    }
    if paths.is_empty() {
        return None;
    }
    let mut out = String::new();
    if gnome_copied_files {
        out.push_str("copy");
        for path in paths {
            out.push('\n');
            if !push_encoded_file_uri(&mut out, path) {
                return None;
            }
        }
    } else {
        for path in paths {
            if !push_encoded_file_uri(&mut out, path) {
                return None;
            }
            out.push_str("\r\n");
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_unicode_and_spaces_and_rejects_remote_or_nul_uris() {
        let paths = [
            PathBuf::from("/home/user/My Photos/café 🌈.png"),
            PathBuf::from("/tmp/plain.txt"),
        ];
        let encoded = format_uri_list(&paths).unwrap();
        assert_eq!(
            encoded,
            "file:///home/user/My%20Photos/caf%C3%A9%20%F0%9F%8C%88.png\r\nfile:///tmp/plain.txt\r\n"
        );
        let with_comments = format!("# comment\r\n\r\n{encoded}");
        assert_eq!(parse_uri_list(&with_comments), Some(paths.to_vec()));
        assert_eq!(
            parse_file_uri("file://LOCALHOST/tmp/a%20b.txt"),
            Some(PathBuf::from("/tmp/a b.txt"))
        );
        assert_eq!(parse_file_uri("file://remote.example/share/a.txt"), None);
        assert_eq!(parse_file_uri("file:///tmp/bad%00name"), None);
        assert_eq!(parse_file_uri("https://example.com/a.txt"), None);
        assert_eq!(parse_uri_list("file:///tmp/ok\r\nfile://evil/x\r\n"), None);
    }

    #[test]
    fn parses_and_formats_gnome_copied_files_and_clipboard_uri_lists() {
        let raw_gnome = b"copy\nfile:///tmp/one%20file.txt\nfile://remote/skip\nfile://localhost/tmp/two.png\n";
        assert_eq!(
            parse_clipboard_file_uris(raw_gnome, true, 16),
            vec!["/tmp/one file.txt", "/tmp/two.png"]
        );
        assert_eq!(
            parse_clipboard_file_uris(b"cut\r\nfile:///tmp/a.txt\r\n", true, 16),
            vec!["/tmp/a.txt"]
        );
        assert!(parse_clipboard_file_uris(b"link\nfile:///tmp/a.txt\n", true, 16).is_empty());
        assert!(parse_clipboard_file_uris(b"copy\nfile:///tmp/a\0b\n", true, 16).is_empty());

        let nul_paths = b"/tmp/a b.txt\0/tmp/c.png\0";
        assert_eq!(
            format_clipboard_file_uris(nul_paths, true).as_deref(),
            Some("copy\nfile:///tmp/a%20b.txt\nfile:///tmp/c.png")
        );
        assert_eq!(
            format_clipboard_file_uris(nul_paths, false).as_deref(),
            Some("file:///tmp/a%20b.txt\r\nfile:///tmp/c.png\r\n")
        );
    }
}
