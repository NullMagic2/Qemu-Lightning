//! Module: lightning.qemu_staticlib
//! Purpose: Single unified Rust staticlib (`liblightning-qemu.a`) linked into QEMU.
//! Created: 2026-12-24
//! Architecture: Re-exports all C-ABI symbols from `lightning_contracts`, `lightning_protocol`,
//! `lightning_venus_device`, and `lightning_display` in one `panic=abort` staticlib so QEMU
//! links Rust's runtime exactly once with zero symbol collisions across `ui/` and `hw/misc/`.

pub use lightning_contracts::ffi::{
    lightning_cursor_convert, lightning_scanout_valid, lightning_venus_event_token,
    lightning_venus_reply_header_valid, lightning_venus_request_valid,
    lightning_venus_ring_descriptor_decode, lightning_venus_sync_value_decode,
};
pub use lightning_display::ffi::*;
pub use lightning_protocol::ffi::{
    ql_protocol_decode_clipboard_html, ql_protocol_format_clipboard_file_uris,
    ql_protocol_free_bytes, ql_protocol_image_dimensions_ok, ql_protocol_is_heif_major_brand,
    ql_protocol_parse_clipboard_file_uris, ql_protocol_png_iend_end, ql_protocol_png_size_ok,
    ql_protocol_valid_encoded_photo,
};
pub use lightning_protocol::sha256::{
    ql_protocol_sha256_finish_hex, ql_protocol_sha256_init, ql_protocol_sha256_update,
};
pub use lightning_venus_device::{
    lightning_venus_free, lightning_venus_new, lightning_venus_read, lightning_venus_reset,
    lightning_venus_set_scanout, lightning_venus_write,
};
