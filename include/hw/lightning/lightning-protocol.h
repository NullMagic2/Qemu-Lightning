/* Module: lightning.qemu.protocol
 * Purpose: C-ABI bindings to pure-Rust `lightning-protocol` media, HTML, URI-list,
 * and SHA-256 validators linked into `liblightning-qemu.a`.
 * Created: 2026-12-24
 * SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HW_MISC_LIGHTNING_PROTOCOL_H
#define HW_MISC_LIGHTNING_PROTOCOL_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

void ql_protocol_free_bytes(uint8_t *ptr, size_t len);
bool ql_protocol_image_dimensions_ok(int32_t width, int32_t height);
bool ql_protocol_png_size_ok(const uint8_t *data, size_t len);
size_t ql_protocol_png_iend_end(const uint8_t *data, size_t len);
bool ql_protocol_is_heif_major_brand(const uint8_t *data, size_t len);
bool ql_protocol_valid_encoded_photo(const uint8_t *data, size_t len);
uint8_t *ql_protocol_decode_clipboard_html(const uint8_t *data, size_t len, size_t *out_len);
uint8_t *ql_protocol_parse_clipboard_file_uris(const uint8_t *data, size_t len,
                                               bool gnome_copied_files, size_t max_files,
                                               size_t *out_len);
uint8_t *ql_protocol_format_clipboard_file_uris(const uint8_t *nul_paths, size_t len,
                                                bool gnome_copied_files, size_t *out_len);

typedef struct QlProtocolSha256 {
    uint32_t state[8];
    uint8_t block[64];
    uint64_t total_bytes;
    uint32_t used;
    uint32_t pad;
} QlProtocolSha256;

void ql_protocol_sha256_init(QlProtocolSha256 *out);
void ql_protocol_sha256_update(QlProtocolSha256 *state, const uint8_t *bytes, size_t count);
void ql_protocol_sha256_finish_hex(QlProtocolSha256 *state, uint8_t *out_hex64);

#endif
