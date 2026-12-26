//! Module: lightning.protocol.sha256
//! Purpose: Pure-Rust FIPS 180-4 SHA-256 streaming hasher with zero external dependencies.
//! Created: 2026-12-24
//! Architecture: Re-exports the freestanding `core`-only implementation from `sha256_core`
//! and adds `std::io::Read` / `String` convenience helpers for host and guest tools.

use std::io::{self, Read};

#[path = "sha256_core.rs"]
mod core_impl;

pub use core_impl::{
    Sha256, digest, encode_hex_buf, is_valid_hex, ql_protocol_sha256_finish_hex,
    ql_protocol_sha256_init, ql_protocol_sha256_update,
};

impl Sha256 {
    pub fn finalize_hex(self) -> String {
        encode_hex(&self.finalize())
    }
}

pub fn encode_hex(digest: &[u8; 32]) -> String {
    let buf = encode_hex_buf(digest);
    String::from_utf8(buf.to_vec()).unwrap()
}

pub fn digest_hex(bytes: &[u8]) -> String {
    encode_hex(&digest(bytes))
}

pub fn digest_reader(reader: &mut impl Read) -> io::Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher.finalize())
}

pub fn digest_reader_hex(reader: &mut impl Read) -> io::Result<String> {
    Ok(encode_hex(&digest_reader(reader)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_fips_180_4_test_vectors() {
        assert_eq!(
            digest_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            digest_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            digest_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let payload: Vec<u8> = (0..10_000).map(|i| (i * 31 % 251) as u8).collect();
        let mut streamed = Sha256::new();
        for chunk in payload.chunks(17) {
            streamed.update(chunk);
        }
        assert_eq!(streamed.finalize(), digest(&payload));
        assert_eq!(
            digest_reader(&mut payload.as_slice()).unwrap(),
            digest(&payload)
        );
    }

    #[test]
    fn c_abi_streaming_matches_fips_vectors() {
        let mut st = Sha256::new();
        let mut hex = [0u8; 64];
        unsafe {
            ql_protocol_sha256_init(&mut st);
            ql_protocol_sha256_update(&mut st, b"ab".as_ptr(), 2);
            ql_protocol_sha256_update(&mut st, b"c".as_ptr(), 1);
            ql_protocol_sha256_finish_hex(&mut st, hex.as_mut_ptr());
        }
        assert_eq!(
            core::str::from_utf8(&hex).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hex_validator_enforces_lowercase_64_chars() {
        assert!(is_valid_hex(&digest_hex(b"hello")));
        assert!(!is_valid_hex(&"A".repeat(64)));
        assert!(!is_valid_hex(&"a".repeat(63)));
        assert!(!is_valid_hex(&"g".repeat(64)));
    }
}
