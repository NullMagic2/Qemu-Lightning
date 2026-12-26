//! Module: lightning.protocol.sha256_core
//! Purpose: Freestanding `core`-only FIPS 180-4 SHA-256 implementation shared across
//! Linux host tools, QEMU, and both i386 (NT5/ReactOS) & amd64 Windows guest setup binaries.
//! Created: 2026-12-24

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const INITIAL_STATE: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Fixed-layout streaming SHA-256 state (`112` bytes, identical on 32-bit and 64-bit targets).
#[repr(C)]
#[derive(Clone, Debug)]
pub struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    total_bytes: u64,
    used: u32,
    _pad: u32,
}

const _: () = assert!(core::mem::size_of::<Sha256>() == 112);

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub const fn new() -> Self {
        Self {
            state: INITIAL_STATE,
            block: [0; 64],
            total_bytes: 0,
            used: 0,
            _pad: 0,
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(bytes.len() as u64);
        let mut pos = 0usize;
        let mut used = (self.used as usize) & 63;
        while pos < bytes.len() {
            if used == 0 && bytes.len() - pos >= 64 {
                let mut blk = [0u8; 64];
                let mut i = 0usize;
                while i < 64 {
                    blk[i] = bytes[pos + i];
                    i += 1;
                }
                self.compress(&blk);
                pos += 64;
            } else {
                let take = (64 - used).min(bytes.len() - pos);
                let mut i = 0usize;
                while i < take {
                    self.block[used + i] = bytes[pos + i];
                    i += 1;
                }
                used += take;
                pos += take;
                if used == 64 {
                    let blk = self.block;
                    self.compress(&blk);
                    used = 0;
                }
            }
        }
        self.used = used as u32;
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let total_bits = self.total_bytes.wrapping_mul(8);
        let mut used = (self.used as usize) & 63;
        self.block[used] = 0x80;
        used += 1;
        if used > 56 {
            while used < 64 {
                self.block[used] = 0;
                used += 1;
            }
            let blk = self.block;
            self.compress(&blk);
            used = 0;
        }
        while used < 56 {
            self.block[used] = 0;
            used += 1;
        }
        let len_be = total_bits.to_be_bytes();
        let mut i = 0usize;
        while i < 8 {
            self.block[56 + i] = len_be[i];
            i += 1;
        }
        let blk = self.block;
        self.compress(&blk);

        let mut out = [0u8; 32];
        let mut idx = 0usize;
        while idx < 8 {
            let be = self.state[idx].to_be_bytes();
            out[idx * 4] = be[0];
            out[idx * 4 + 1] = be[1];
            out[idx * 4 + 2] = be[2];
            out[idx * 4 + 3] = be[3];
            idx += 1;
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        let mut i = 0usize;
        while i < 16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
            i += 1;
        }
        while i < 64 {
            let a = w[i - 15];
            let b = w[i - 2];
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
            i += 1;
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        let mut round = 0usize;
        while round < 64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[round])
                .wrapping_add(w[round]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
            round += 1;
        }

        let delta = [a, b, c, d, e, f, g, h];
        let mut idx = 0usize;
        while idx < 8 {
            self.state[idx] = self.state[idx].wrapping_add(delta[idx]);
            idx += 1;
        }
    }
}

pub fn encode_hex_buf(digest: &[u8; 32]) -> [u8; 64] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    let mut i = 0usize;
    while i < 32 {
        let byte = digest[i];
        out[i * 2] = HEX[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
        i += 1;
    }
    out
}

#[allow(dead_code)]
pub fn is_valid_hex(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return false;
    }
    let mut i = 0usize;
    while i < 64 {
        let c = bytes[i];
        if !c.is_ascii_digit() && !(b'a'..=b'f').contains(&c) {
            return false;
        }
        i += 1;
    }
    true
}

#[allow(dead_code)]
pub fn digest(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize()
}

// ---- Freestanding C-ABI (replaces `lightning/guest-packages/guest/sha256.cpp`) ----

#[no_mangle]
pub unsafe extern "C" fn ql_protocol_sha256_init(out: *mut Sha256) {
    if !out.is_null() {
        out.write(Sha256::new());
    }
}

#[no_mangle]
pub unsafe extern "C" fn ql_protocol_sha256_update(
    state: *mut Sha256,
    bytes: *const u8,
    count: usize,
) {
    if state.is_null() || bytes.is_null() || count == 0 {
        return;
    }
    let slice = core::slice::from_raw_parts(bytes, count);
    (*state).update(slice);
}

#[no_mangle]
pub unsafe extern "C" fn ql_protocol_sha256_finish_hex(state: *mut Sha256, out_hex64: *mut u8) {
    if state.is_null() || out_hex64.is_null() {
        return;
    }
    let snapshot = (*state).clone();
    let hex = encode_hex_buf(&snapshot.finalize());
    core::ptr::copy_nonoverlapping(hex.as_ptr(), out_hex64, 64);
}
