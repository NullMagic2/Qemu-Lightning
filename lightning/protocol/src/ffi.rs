//! Module: lightning.protocol.ffi
//! Purpose: C-ABI bindings exposing pure-Rust PNG/HEIF media sniffing, HTML decoding,
//! `text/uri-list` / `x-special/gnome-copied-files` parsing & formatting, and SHA-256
//! to QEMU's `ui/clipboard.c` and `ui/gtk-clipboard.c`.
//! Created: 2026-12-24

use crate::{html, media, uri_list};

fn alloc_c_bytes(mut bytes: Vec<u8>, out_len: *mut usize) -> *mut u8 {
    let len = bytes.len();
    bytes.push(0); // Always NUL-terminate so C callers can also treat it as a C string.
    let boxed = bytes.into_boxed_slice();
    unsafe {
        if !out_len.is_null() {
            *out_len = len;
        }
    }
    Box::into_raw(boxed) as *mut u8
}

/// Free a buffer returned by any `ql_protocol_*` allocating function, passing the
/// exact `out_len` that the function wrote.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_free_bytes(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let slice = core::ptr::slice_from_raw_parts_mut(ptr, len + 1);
    drop(unsafe { Box::from_raw(slice) });
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_protocol_image_dimensions_ok(width: i32, height: i32) -> bool {
    width > 0 && height > 0 && media::valid_image_dimensions(width as u32, height as u32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_png_size_ok(data: *const u8, len: usize) -> bool {
    if data.is_null() || len == 0 {
        return false;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data, len) };
    media::png_dimensions(bytes).is_some()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_png_iend_end(data: *const u8, len: usize) -> usize {
    if data.is_null() || len == 0 {
        return 0;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data, len) };
    media::png_iend_end(bytes).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_is_heif_major_brand(data: *const u8, len: usize) -> bool {
    if data.is_null() || len == 0 {
        return false;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data, len) };
    media::is_heif_major_brand(bytes)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_valid_encoded_photo(data: *const u8, len: usize) -> bool {
    if data.is_null() || len == 0 {
        return false;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data, len) };
    media::valid_encoded_photo(bytes)
}

/// Decode raw UTF-16LE/UTF-16BE BOM or UTF-8 HTML clipboard payload into a newly
/// allocated NUL-terminated UTF-8 buffer. Returns NULL on invalid/oversized input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_decode_clipboard_html(
    data: *const u8,
    len: usize,
    out_len: *mut usize,
) -> *mut u8 {
    if !out_len.is_null() {
        unsafe { *out_len = 0 };
    }
    if data.is_null() || len == 0 {
        return core::ptr::null_mut();
    }
    let raw = unsafe { core::slice::from_raw_parts(data, len) };
    let Some(decoded) = html::decode_clipboard_html(raw) else {
        return core::ptr::null_mut();
    };
    alloc_c_bytes(decoded.into_bytes(), out_len)
}

/// Parse clipboard `text/uri-list` or `x-special/gnome-copied-files` bytes into a
/// NUL-delimited byte array of local UTF-8 POSIX paths (`path1\0path2\0`).
/// Returns NULL when no valid local paths are present.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_parse_clipboard_file_uris(
    data: *const u8,
    len: usize,
    gnome_copied_files: bool,
    max_files: usize,
    out_len: *mut usize,
) -> *mut u8 {
    if !out_len.is_null() {
        unsafe { *out_len = 0 };
    }
    if data.is_null() || len == 0 || max_files == 0 {
        return core::ptr::null_mut();
    }
    let raw = unsafe { core::slice::from_raw_parts(data, len) };
    let paths = uri_list::parse_clipboard_file_uris(raw, gnome_copied_files, max_files);
    if paths.is_empty() {
        return core::ptr::null_mut();
    }
    let mut packed = Vec::new();
    for path in paths {
        packed.extend_from_slice(path.as_bytes());
        packed.push(0);
    }
    alloc_c_bytes(packed, out_len)
}

/// Format NUL-delimited POSIX paths into `x-special/gnome-copied-files` or RFC 2483
/// `text/uri-list`. Returns NULL if no valid absolute paths exist.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_protocol_format_clipboard_file_uris(
    nul_paths: *const u8,
    len: usize,
    gnome_copied_files: bool,
    out_len: *mut usize,
) -> *mut u8 {
    if !out_len.is_null() {
        unsafe { *out_len = 0 };
    }
    if nul_paths.is_null() || len == 0 {
        return core::ptr::null_mut();
    }
    let raw = unsafe { core::slice::from_raw_parts(nul_paths, len) };
    let Some(formatted) = uri_list::format_clipboard_file_uris(raw, gnome_copied_files) else {
        return core::ptr::null_mut();
    };
    alloc_c_bytes(formatted.into_bytes(), out_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_media_html_and_uri_round_trips() {
        assert!(ql_protocol_image_dimensions_ok(1920, 1080));
        assert!(!ql_protocol_image_dimensions_ok(0, 100));
        assert!(!ql_protocol_image_dimensions_ok(40000, 100));

        let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        assert!(unsafe { ql_protocol_is_heif_major_brand(heic.as_ptr(), heic.len()) });
        assert!(unsafe { ql_protocol_valid_encoded_photo(heic.as_ptr(), heic.len()) });

        let mut html_len = 0usize;
        let html_ptr = unsafe {
            ql_protocol_decode_clipboard_html(b"<b>ok</b>\0".as_ptr(), 10, &mut html_len)
        };
        assert!(!html_ptr.is_null());
        assert_eq!(html_len, 9);
        let html_slice = unsafe { core::slice::from_raw_parts(html_ptr, html_len) };
        assert_eq!(html_slice, b"<b>ok</b>");
        unsafe { ql_protocol_free_bytes(html_ptr, html_len) };

        let mut parsed_len = 0usize;
        let raw_uris = b"copy\nfile:///tmp/my%20doc.pdf\n";
        let parsed_ptr = unsafe {
            ql_protocol_parse_clipboard_file_uris(
                raw_uris.as_ptr(),
                raw_uris.len(),
                true,
                8,
                &mut parsed_len,
            )
        };
        assert!(!parsed_ptr.is_null());
        let parsed = unsafe { core::slice::from_raw_parts(parsed_ptr, parsed_len) };
        assert_eq!(parsed, b"/tmp/my doc.pdf\0");

        let mut fmt_len = 0usize;
        let fmt_ptr = unsafe {
            ql_protocol_format_clipboard_file_uris(parsed_ptr, parsed_len, false, &mut fmt_len)
        };
        assert!(!fmt_ptr.is_null());
        let formatted = unsafe { core::slice::from_raw_parts(fmt_ptr, fmt_len) };
        assert_eq!(formatted, b"file:///tmp/my%20doc.pdf\r\n");

        unsafe {
            ql_protocol_free_bytes(fmt_ptr, fmt_len);
            ql_protocol_free_bytes(parsed_ptr, parsed_len);
        }
    }
}
