//! Module: lightning.protocol.bundle
//! Purpose: Shared v1 guest-package executable overlay format constants, path rules, and verification.
//! Created: 2026-12-24
//! Architecture: Single source of truth for QLPKG001 layout and relative-path validation.
use crate::{sha256, wire};
use std::{
    collections::BTreeSet,
    io,
    path::{Component, Path},
};

pub const MAGIC: &[u8; 8] = b"QLPKG001";
pub const TRAILER_SIZE: usize = 56;
pub const ENTRY_HEADER_SIZE: usize = 44;
pub const MAX_ENTRIES: usize = 1024;
pub const MAX_PAYLOAD_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_TOTAL_PAYLOAD_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_BUNDLE_BYTES: u64 = MAX_TOTAL_PAYLOAD_BYTES + 1024 * 1024;
pub const MAX_PATH_BYTES: usize = 180;

/// Strict ASCII relative path rule shared by guest package catalogs and QLPKG001 bundles.
pub fn is_safe_package_relative_path(text: &str) -> bool {
    !text.is_empty()
        && text.len() < MAX_PATH_BYTES
        && text.is_ascii()
        && !text.bytes().any(|byte| byte < 32)
        && !text.contains([
            '\\', ':', '\n', '\r', '%', ';', '=', '"', '*', '?', '<', '>', '|',
        ])
        && Path::new(text)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && text.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with([' ', '.'])
                && !wire::is_reserved_windows_name(part)
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleTrailer {
    pub offset: u64,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl BundleTrailer {
    pub fn encode(&self) -> [u8; TRAILER_SIZE] {
        let mut out = [0u8; TRAILER_SIZE];
        out[0..8].copy_from_slice(MAGIC);
        out[8..16].copy_from_slice(&self.offset.to_le_bytes());
        out[16..24].copy_from_slice(&self.size.to_le_bytes());
        out[24..56].copy_from_slice(&self.sha256);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != TRAILER_SIZE || &bytes[0..8] != MAGIC {
            return None;
        }
        Some(Self {
            offset: u64::from_le_bytes(bytes[8..16].try_into().ok()?),
            size: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
            sha256: bytes[24..56].try_into().ok()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedEntry {
    pub path: String,
    pub data_offset: usize,
    pub data_len: usize,
    pub sha256: [u8; 32],
}

/// Verify an in-memory QLPKG001 standalone executable overlay end-to-end.
pub fn verify_bundle_bytes(data: &[u8]) -> io::Result<Vec<VerifiedEntry>> {
    if data.len() < TRAILER_SIZE {
        return Err(wire::fail("Missing bundle trailer"));
    }
    let body_end = data.len() - TRAILER_SIZE;
    let trailer = BundleTrailer::decode(&data[body_end..])
        .ok_or_else(|| wire::fail("Invalid bundle magic"))?;
    if trailer.offset < 2
        || trailer.offset > body_end as u64
        || trailer.size < 4
        || trailer.size > MAX_BUNDLE_BYTES
        || trailer.size != body_end as u64 - trailer.offset
    {
        return Err(wire::fail("Invalid bundle bounds"));
    }
    let start = trailer.offset as usize;
    let body = &data[start..body_end];
    if sha256::digest(body) != trailer.sha256 {
        return Err(wire::fail("Bundle archive digest mismatch"));
    }
    let count = u32::from_le_bytes(body[0..4].try_into().unwrap()) as usize;
    if count == 0 || count > MAX_ENTRIES {
        return Err(wire::fail("Invalid bundle entry count"));
    }
    let mut cursor = 4usize;
    let mut seen = BTreeSet::new();
    let mut has_plan = false;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let header_end = cursor
            .checked_add(ENTRY_HEADER_SIZE)
            .filter(|&end| end <= body.len())
            .ok_or_else(|| wire::fail("Truncated bundle entry header"))?;
        let header = &body[cursor..header_end];
        let name_len = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
        let file_size = u64::from_le_bytes(header[4..12].try_into().unwrap());
        let expected_hash: [u8; 32] = header[12..44].try_into().unwrap();
        if name_len == 0 || name_len >= MAX_PATH_BYTES || file_size > MAX_PAYLOAD_BYTES {
            return Err(wire::fail("Invalid bundle entry bounds"));
        }
        let name_end = header_end
            .checked_add(name_len)
            .filter(|&end| end <= body.len())
            .ok_or_else(|| wire::fail("Truncated bundle entry name"))?;
        let name = std::str::from_utf8(&body[header_end..name_end])
            .map_err(|_| wire::fail("Non-UTF-8 bundle entry name"))?;
        if !is_safe_package_relative_path(name) || !seen.insert(name.to_ascii_lowercase()) {
            return Err(wire::fail("Unsafe or duplicate bundle entry path"));
        }
        has_plan |= name.eq_ignore_ascii_case("setup.ini");
        let file_len = usize::try_from(file_size).map_err(|_| wire::fail("Bundle entry overflow"))?;
        let data_end = name_end
            .checked_add(file_len)
            .filter(|&end| end <= body.len())
            .ok_or_else(|| wire::fail("Truncated bundle entry payload"))?;
        let payload = &body[name_end..data_end];
        if sha256::digest(payload) != expected_hash {
            return Err(wire::fail("Bundle entry digest mismatch"));
        }
        entries.push(VerifiedEntry {
            path: name.to_owned(),
            data_offset: start + name_end,
            data_len: file_len,
            sha256: expected_hash,
        });
        cursor = data_end;
    }
    if cursor != body.len() || !has_plan {
        return Err(wire::fail("Incomplete bundle archive"));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_fixture(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = b"MZstub-exe".to_vec();
        let offset = out.len() as u64;
        let mut body = Vec::new();
        body.extend_from_slice(&(files.len() as u32).to_le_bytes());
        for (name, bytes) in files {
            body.extend_from_slice(&(name.len() as u32).to_le_bytes());
            body.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            body.extend_from_slice(&sha256::digest(bytes));
            body.extend_from_slice(name.as_bytes());
            body.extend_from_slice(bytes);
        }
        let trailer = BundleTrailer {
            offset,
            size: body.len() as u64,
            sha256: sha256::digest(&body),
        };
        out.extend_from_slice(&body);
        out.extend_from_slice(&trailer.encode());
        out
    }

    #[test]
    fn verifies_valid_bundle_and_rejects_tampering_or_traversal() {
        let valid = build_fixture(&[
            ("setup.ini", b"[setup]\nschema=1\n"),
            ("pkg/driver.sys", b"binary-payload"),
        ]);
        let entries = verify_bundle_bytes(&valid).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "setup.ini");
        assert_eq!(
            &valid[entries[1].data_offset..entries[1].data_offset + entries[1].data_len],
            b"binary-payload"
        );

        let mut tampered = valid.clone();
        tampered[entries[1].data_offset] ^= 0xff;
        assert!(verify_bundle_bytes(&tampered).is_err());

        let traversal = build_fixture(&[
            ("setup.ini", b"[setup]\n"),
            ("../escape.bin", b"bad"),
        ]);
        assert!(verify_bundle_bytes(&traversal).is_err());

        let missing_plan = build_fixture(&[("pkg/file.bin", b"ok")]);
        assert!(verify_bundle_bytes(&missing_plan).is_err());
    }
}
