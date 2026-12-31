//! Module: lightning.tools.pe_sign
//! Purpose: Build-time Authenticode PE and Microsoft Security Catalog V2 signing on Linux.
//! Created: 2026-12-31
//! Architecture: Pure-Rust ASN.1 DER / PKCS#7 / Authenticode / CryptCAT V2 encoder using
//! `/usr/bin/openssl` solely for RSA-2048 X.509 certificate creation and PKCS#1 v1.5 signing.
//! Eliminates all runtime guest PowerShell / WDK signing and unsigned PE overlays.

use crate::layout::Layout;
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[path = "../../lightning/protocol/src/sha256_core.rs"]
#[allow(dead_code)]
mod sha256_core;
use sha256_core::Sha256;

pub const CERT_FILENAME: &str = "QemuLightningGraphics.cer";
pub const CAT_FILENAME: &str = "QemuLightningGraphics.cat";
pub const CERT_SUBJECT: &str = "/CN=Qemu Lightning development driver signing";
pub const INF2CAT_OS_TARGETS: &str = "10_GE_X64,10_25H2_X64";
pub const HARDWARE_ID: &str = "PCI\\VEN_1234&DEV_11F1";

const OID_PKCS7_SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
const OID_SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const OID_RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x03];
const OID_MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];
const OID_SPC_INDIRECT_DATA: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x04];
const OID_SPC_STATEMENT_TYPE: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x0b];
const OID_SPC_SP_OPUS_INFO: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x0c];
const OID_SPC_INDIVIDUAL_CODE_SIGNING: &[u8] =
    &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x15];
const OID_CTL: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0a, 0x01];
const OID_CATALOG_LIST: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0c, 0x01, 0x01];
const OID_CATALOG_LIST_MEMBER_V2: &[u8] =
    &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0c, 0x01, 0x03];
const OID_CAT_NAMEVALUE: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0c, 0x02, 0x01];
const OID_CAT_MEMBERINFO2: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0c, 0x02, 0x03];

/// Exact DER `SpcAttributeTypeAndOptionalValue` for PE Authenticode `WIN_CERTIFICATE`.
const SPC_PE_IMAGE_DATA_WINCERT: &[u8] = &[
    0x30, 0x17, 0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x0f, 0x30,
    0x09, 0x03, 0x01, 0x00, 0xa0, 0x04, 0xa2, 0x02, 0x80, 0x00,
];
/// Exact DER `SpcAttributeTypeAndOptionalValue` for PE members in Security Catalog V2.
const SPC_PE_IMAGE_DATA_CAT: &[u8] = &[
    0x30, 0x18, 0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x0f, 0x30,
    0x0a, 0x03, 0x02, 0x05, 0xa0, 0xa0, 0x04, 0xa2, 0x02, 0x80, 0x00,
];
/// Exact DER `SpcAttributeTypeAndOptionalValue` for flat files (`.inf`/`.json`) in Catalog V2.
const SPC_CAB_DATA_CAT: &[u8] = &[
    0x30, 0x10, 0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x19, 0xa2,
    0x02, 0x80, 0x00,
];

/// Pure-Rust FIPS 180-4 SHA-1 streaming hasher (required for dual-hash Catalog V2 entries).
#[derive(Clone)]
struct Sha1 {
    state: [u32; 5],
    total_len: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Sha1 {
    fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0],
            total_len: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().unwrap();
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 20] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        Self::compress(&mut self.state, &self.buf);
        let mut out = [0u8; 20];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let len = content.len();
    let mut out = Vec::with_capacity(6 + len);
    out.push(tag);
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xFFFF {
        out.push(0x82);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else if len <= 0xFF_FFFF {
        out.push(0x83);
        let b = (len as u32).to_be_bytes();
        out.extend_from_slice(&b[1..4]);
    } else {
        out.push(0x84);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(content);
    out
}

fn der_seq(parts: &[&[u8]]) -> Vec<u8> {
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let mut body = Vec::with_capacity(total);
    for p in parts {
        body.extend_from_slice(p);
    }
    der_tlv(0x30, &body)
}

fn der_set_sorted(mut items: Vec<Vec<u8>>) -> Vec<u8> {
    items.sort();
    let total: usize = items.iter().map(|p| p.len()).sum();
    let mut body = Vec::with_capacity(total);
    for item in &items {
        body.extend_from_slice(item);
    }
    der_tlv(0x31, &body)
}

fn der_oid(oid_body: &[u8]) -> Vec<u8> {
    der_tlv(0x06, oid_body)
}

fn der_octet_string(bytes: &[u8]) -> Vec<u8> {
    der_tlv(0x04, bytes)
}

fn der_null() -> [u8; 2] {
    [0x05, 0x00]
}

fn der_alg_id(oid_body: &[u8]) -> Vec<u8> {
    let oid = der_oid(oid_body);
    let null = der_null();
    der_seq(&[&oid, &null])
}

fn der_digest_info_sha256(digest: &[u8; 32]) -> Vec<u8> {
    let alg = der_alg_id(OID_SHA256);
    let oct = der_octet_string(digest);
    der_seq(&[&alg, &oct])
}

fn der_bmp_string_utf16be(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    der_tlv(0x1E, &bytes)
}

fn utf16le_nul_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn der_cat_name_value(name: &str, value: &str) -> Vec<u8> {
    let bmp = der_bmp_string_utf16be(name);
    // CRYPTCAT_ATTR_NAMEASCII | CRYPTCAT_ATTR_DATAASCII | CRYPTCAT_ATTR_AUTHENTICATED = 0x10010001
    let flags = [0x02, 0x04, 0x10, 0x01, 0x00, 0x01];
    let val = der_octet_string(&utf16le_nul_bytes(value));
    der_seq(&[&bmp, &flags, &val])
}

fn der_attribute(oid_body: &[u8], value_der: &[u8]) -> Vec<u8> {
    let oid = der_oid(oid_body);
    let set = der_tlv(0x31, value_der);
    der_seq(&[&oid, &set])
}

/// Read one DER TLV at `input`, returning `(tag, full_tlv, inner_value, remainder)`.
fn read_der_tlv(input: &[u8]) -> io::Result<(u8, &[u8], &[u8], &[u8])> {
    if input.len() < 2 {
        return Err(io::Error::other("Truncated DER header"));
    }
    let tag = input[0];
    let b1 = input[1];
    let (hdr_len, val_len) = if b1 & 0x80 == 0 {
        (2usize, b1 as usize)
    } else {
        let count = (b1 & 0x7F) as usize;
        if count == 0 || count > 4 || input.len() < 2 + count {
            return Err(io::Error::other("Unsupported DER length"));
        }
        let mut len = 0usize;
        for &b in &input[2..2 + count] {
            len = (len << 8) | (b as usize);
        }
        (2 + count, len)
    };
    let end = hdr_len
        .checked_add(val_len)
        .filter(|&e| e <= input.len())
        .ok_or_else(|| io::Error::other("DER value exceeds buffer"))?;
    Ok((
        tag,
        &input[..end],
        &input[hdr_len..end],
        &input[end..],
    ))
}

/// Extract `(issuer_full_tlv, serial_full_tlv)` from an X.509 DER certificate.
fn parse_cert_issuer_and_serial(cert_der: &[u8]) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let (tag, _, cert_body, _) = read_der_tlv(cert_der)?;
    if tag != 0x30 {
        return Err(io::Error::other("X.509 certificate is not a DER SEQUENCE"));
    }
    let (tbs_tag, _, mut tbs_cursor, _) = read_der_tlv(cert_body)?;
    if tbs_tag != 0x30 {
        return Err(io::Error::other("TBSCertificate is not a DER SEQUENCE"));
    }
    let (first_tag, first_tlv, _, rest) = read_der_tlv(tbs_cursor)?;
    let serial_tlv = if first_tag == 0xA0 {
        let (s_tag, s_tlv, _, after_serial) = read_der_tlv(rest)?;
        if s_tag != 0x02 {
            return Err(io::Error::other("Missing certificate serialNumber INTEGER"));
        }
        tbs_cursor = after_serial;
        s_tlv
    } else if first_tag == 0x02 {
        tbs_cursor = rest;
        first_tlv
    } else {
        return Err(io::Error::other("Unexpected TBSCertificate header field"));
    };
    // Skip `signature` AlgorithmIdentifier, then read `issuer` Name SEQUENCE.
    let (_, _, _, after_sig_alg) = read_der_tlv(tbs_cursor)?;
    let (issuer_tag, issuer_tlv, _, _) = read_der_tlv(after_sig_alg)?;
    if issuer_tag != 0x30 {
        return Err(io::Error::other("Certificate issuer is not a DER SEQUENCE"));
    }
    Ok((issuer_tlv.to_vec(), serial_tlv.to_vec()))
}

struct PeLayout {
    checksum_offset: usize,
    security_dir_offset: usize,
    payload_end: usize,
}

fn parse_pe_layout(bytes: &[u8]) -> io::Result<PeLayout> {
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return Err(io::Error::other("Not a valid MZ PE executable"));
    }
    let pe_off = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    if pe_off + 24 + 152 > bytes.len() || &bytes[pe_off..pe_off + 4] != b"PE\0\0" {
        return Err(io::Error::other("Missing PE\\0\\0 signature"));
    }
    let opt_off = pe_off + 24;
    let magic = u16::from_le_bytes(bytes[opt_off..opt_off + 2].try_into().unwrap());
    let checksum_offset = opt_off + 64;
    let security_dir_offset = match magic {
        0x010B => opt_off + 128,
        0x020B => opt_off + 144,
        _ => return Err(io::Error::other(format!("Unsupported PE magic 0x{magic:04x}"))),
    };
    let sec_va = u32::from_le_bytes(
        bytes[security_dir_offset..security_dir_offset + 4]
            .try_into()
            .unwrap(),
    ) as usize;
    let sec_sz = u32::from_le_bytes(
        bytes[security_dir_offset + 4..security_dir_offset + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    let payload_end = if sec_va != 0 {
        if sec_va > bytes.len() || sec_va + sec_sz != bytes.len() {
            return Err(io::Error::other(
                "PE has unexpected non-trailing Certificate Table",
            ));
        }
        sec_va
    } else {
        bytes.len()
    };
    Ok(PeLayout {
        checksum_offset,
        security_dir_offset,
        payload_end,
    })
}

fn compute_pe_digests(bytes: &[u8], pe: &PeLayout) -> ([u8; 20], [u8; 32]) {
    let chunks = [
        &bytes[..pe.checksum_offset],
        &bytes[pe.checksum_offset + 4..pe.security_dir_offset],
        &bytes[pe.security_dir_offset + 8..pe.payload_end],
    ];
    let mut h1 = Sha1::new();
    let mut h256 = Sha256::new();
    for chunk in chunks {
        h1.update(chunk);
        h256.update(chunk);
    }
    (h1.finalize(), h256.finalize())
}

fn compute_pe_checksum(bytes: &[u8], checksum_offset: usize) -> u32 {
    let mut sum: u64 = 0;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if i != checksum_offset && i != checksum_offset + 2 {
            let word = u16::from_le_bytes([bytes[i], bytes[i + 1]]) as u64;
            sum += word;
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        i += 2;
    }
    if i < bytes.len() {
        sum += bytes[i] as u64;
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    sum = (sum & 0xFFFF) + (sum >> 16);
    (sum as u32).wrapping_add(bytes.len() as u32)
}

#[derive(Clone)]
pub enum CatalogMemberKind {
    Pe {
        sha1: [u8; 20],
        sha256: [u8; 32],
    },
    Flat {
        sha1: [u8; 20],
        sha256: [u8; 32],
    },
}

#[derive(Clone)]
pub struct CatalogEntry {
    pub filename: String,
    pub kind: CatalogMemberKind,
}

pub struct CodeSigner {
    key_path: PathBuf,
    cert_path: PathBuf,
    cert_der: Vec<u8>,
    issuer_tlv: Vec<u8>,
    serial_tlv: Vec<u8>,
}

impl CodeSigner {
    pub fn load_or_create(layout: &Layout) -> io::Result<Self> {
        let dir = layout.binaries.join("signing");
        fs::create_dir_all(&dir)?;
        let key_path = dir.join("ql-codesign.key");
        let cert_path = dir.join("ql-codesign.cer");
        if !key_path.is_file() || !cert_path.is_file() {
            Self::generate_keypair(&key_path, &cert_path)?;
        }
        let cert_der = fs::read(&cert_path)?;
        let (issuer_tlv, serial_tlv) = parse_cert_issuer_and_serial(&cert_der)?;
        Ok(Self {
            key_path,
            cert_path,
            cert_der,
            issuer_tlv,
            serial_tlv,
        })
    }

    #[cfg(test)]
    fn from_dir_for_test(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let key_path = dir.join("test-codesign.key");
        let cert_path = dir.join("test-codesign.cer");
        Self::generate_keypair(&key_path, &cert_path)?;
        let cert_der = fs::read(&cert_path)?;
        let (issuer_tlv, serial_tlv) = parse_cert_issuer_and_serial(&cert_der)?;
        Ok(Self {
            key_path,
            cert_path,
            cert_der,
            issuer_tlv,
            serial_tlv,
        })
    }

    fn generate_keypair(key_path: &Path, cert_path: &Path) -> io::Result<()> {
        let cnf_path = key_path.with_extension("openssl.cnf");
        let cn = CERT_SUBJECT.strip_prefix("/CN=").unwrap_or(CERT_SUBJECT);
        fs::write(
            &cnf_path,
            format!(
                "[req]\ndistinguished_name = dn\nx509_extensions = codesign_ext\nprompt = no\n[dn]\nCN = {cn}\n[codesign_ext]\nkeyUsage = critical, digitalSignature\nextendedKeyUsage = codeSigning\nsubjectKeyIdentifier = hash\n"
            ),
        )?;
        let status = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-sha256",
                "-days",
                "3650",
                "-config",
            ])
            .arg(&cnf_path)
            .args(["-extensions", "codesign_ext", "-keyout"])
            .arg(key_path)
            .args(["-outform", "DER", "-out"])
            .arg(cert_path)
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_file(&cnf_path);
        let status = status?;
        if !status.success() {
            return Err(io::Error::other(
                "openssl req failed while generating code-signing certificate",
            ));
        }
        fs::set_permissions(key_path, fs::Permissions::from_mode(0o600))?;
        Ok(())
    }

    pub fn cert_path(&self) -> &Path {
        &self.cert_path
    }

    fn rsa_sign_sha256(&self, data: &[u8]) -> io::Result<Vec<u8>> {
        let mut child = Command::new("openssl")
            .args(["dgst", "-sha256", "-sign"])
            .arg(&self.key_path)
            .arg("-binary")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(data)?;
        let out = child.wait_with_output()?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err(io::Error::other(format!(
                "openssl dgst -sign failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(out.stdout)
    }

    fn build_pkcs7_signed_data(
        &self,
        content_type_oid: &[u8],
        inner_content_seq_body: &[u8],
    ) -> io::Result<Vec<u8>> {
        let msg_digest = sha256_core::digest(inner_content_seq_body);
        let content_seq = der_tlv(0x30, inner_content_seq_body);
        let content_explicit = der_tlv(0xA0, &content_seq);
        let ct_oid = der_oid(content_type_oid);
        let content_info = der_seq(&[&ct_oid, &content_explicit]);

        let opus_val = [0x30, 0x08, 0xa0, 0x02, 0x80, 0x00, 0xa1, 0x02, 0x80, 0x00];
        let stmt_oid = der_oid(OID_SPC_INDIVIDUAL_CODE_SIGNING);
        let stmt_val = der_tlv(0x30, &stmt_oid);
        let md_oct = der_octet_string(&msg_digest);

        let auth_attrs_set = der_set_sorted(vec![
            der_attribute(OID_CONTENT_TYPE, &ct_oid),
            der_attribute(OID_SPC_SP_OPUS_INFO, &opus_val),
            der_attribute(OID_SPC_STATEMENT_TYPE, &stmt_val),
            der_attribute(OID_MESSAGE_DIGEST, &md_oct),
        ]);
        let signature = self.rsa_sign_sha256(&auth_attrs_set)?;
        // In SignerInfo, authenticatedAttributes uses `[0] IMPLICIT SET OF` (0xA0).
        let mut auth_attrs_implicit = auth_attrs_set;
        auth_attrs_implicit[0] = 0xA0;

        let v1 = [0x02, 0x01, 0x01];
        let issuer_and_serial = der_seq(&[&self.issuer_tlv, &self.serial_tlv]);
        let sha256_alg = der_alg_id(OID_SHA256);
        let rsa_alg = der_alg_id(OID_RSA_ENCRYPTION);
        let sig_oct = der_octet_string(&signature);
        let signer_info = der_seq(&[
            &v1,
            &issuer_and_serial,
            &sha256_alg,
            &auth_attrs_implicit,
            &rsa_alg,
            &sig_oct,
        ]);
        let signer_infos = der_tlv(0x31, &signer_info);
        let digest_algs = der_tlv(0x31, &sha256_alg);
        let certs = der_tlv(0xA0, &self.cert_der);
        let signed_data = der_seq(&[&v1, &digest_algs, &content_info, &certs, &signer_infos]);
        let signed_data_explicit = der_tlv(0xA0, &signed_data);
        let pkcs7_oid = der_oid(OID_PKCS7_SIGNED_DATA);
        Ok(der_seq(&[&pkcs7_oid, &signed_data_explicit]))
    }

    /// Sign a Windows PE32 / PE32+ image (`.exe`, `.dll`, `.sys`) in place with SHA-256 Authenticode,
    /// returning `(pe_sha1, pe_sha256)` suitable for Security Catalog V2 inclusion.
    pub fn sign_pe_file(&self, path: &Path) -> io::Result<([u8; 20], [u8; 32])> {
        let mut bytes = fs::read(path)?;
        let initial = parse_pe_layout(&bytes)?;
        // Strip any prior trailing signature and zero Certificate Table entry before aligning.
        bytes.truncate(initial.payload_end);
        bytes[initial.security_dir_offset..initial.security_dir_offset + 8].fill(0);
        while bytes.len() % 8 != 0 {
            bytes.push(0);
        }
        let aligned = parse_pe_layout(&bytes)?;
        let (pe_sha1, pe_sha256) = compute_pe_digests(&bytes, &aligned);

        let digest_info = der_digest_info_sha256(&pe_sha256);
        let mut spc_body =
            Vec::with_capacity(SPC_PE_IMAGE_DATA_WINCERT.len() + digest_info.len());
        spc_body.extend_from_slice(SPC_PE_IMAGE_DATA_WINCERT);
        spc_body.extend_from_slice(&digest_info);

        let pkcs7 = self.build_pkcs7_signed_data(OID_SPC_INDIRECT_DATA, &spc_body)?;
        let raw_cert_len = 8 + pkcs7.len();
        let padded_cert_len = (raw_cert_len + 7) & !7;
        let sec_va = bytes.len() as u32;
        let sec_sz = padded_cert_len as u32;

        bytes[aligned.security_dir_offset..aligned.security_dir_offset + 4]
            .copy_from_slice(&sec_va.to_le_bytes());
        bytes[aligned.security_dir_offset + 4..aligned.security_dir_offset + 8]
            .copy_from_slice(&sec_sz.to_le_bytes());
        bytes.extend_from_slice(&sec_sz.to_le_bytes());
        bytes.extend_from_slice(&0x0200u16.to_le_bytes()); // WIN_CERT_REVISION_2_0
        bytes.extend_from_slice(&0x0002u16.to_le_bytes()); // WIN_CERT_TYPE_PKCS_SIGNED_DATA
        bytes.extend_from_slice(&pkcs7);
        bytes.resize(sec_va as usize + padded_cert_len, 0);

        let checksum = compute_pe_checksum(&bytes, aligned.checksum_offset);
        bytes[aligned.checksum_offset..aligned.checksum_offset + 4]
            .copy_from_slice(&checksum.to_le_bytes());

        let tmp = path.with_extension("signing.tmp");
        fs::write(&tmp, &bytes)?;
        if let Ok(meta) = fs::metadata(path) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        fs::rename(&tmp, path)?;
        Ok((pe_sha1, pe_sha256))
    }

    pub fn hash_flat_file(path: &Path) -> io::Result<([u8; 20], [u8; 32])> {
        let bytes = fs::read(path)?;
        let mut h1 = Sha1::new();
        h1.update(&bytes);
        let mut h256 = Sha256::new();
        h256.update(&bytes);
        Ok((h1.finalize(), h256.finalize()))
    }

    /// Build and Authenticode-sign a Microsoft Security Catalog V2 (`.cat`) file.
    pub fn build_signed_catalog(
        &self,
        entries: &[CatalogEntry],
        os_targets: &str,
        hardware_id: &str,
        out_cat: &Path,
    ) -> io::Result<()> {
        let mut members: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(entries.len() * 2);
        let mut id_hasher = Sha256::new();

        for entry in entries {
            id_hasher.update(entry.filename.as_bytes());
            let name_attr = der_attribute(
                OID_CAT_NAMEVALUE,
                &der_cat_name_value("FilePath", &entry.filename),
            );
            match &entry.kind {
                CatalogMemberKind::Pe { sha1, sha256 } => {
                    id_hasher.update(sha256);
                    let mi2_attr = der_attribute(OID_CAT_MEMBERINFO2, &[0x80, 0x00]);
                    let digest_info = der_digest_info_sha256(sha256);
                    let spc = der_seq(&[SPC_PE_IMAGE_DATA_CAT, &digest_info]);
                    let spc_attr = der_attribute(OID_SPC_INDIRECT_DATA, &spc);

                    let oct256 = der_octet_string(sha256);
                    let set256 =
                        der_set_sorted(vec![mi2_attr.clone(), name_attr.clone(), spc_attr]);
                    members.push((sha256.to_vec(), der_seq(&[&oct256, &set256])));

                    let oct1 = der_octet_string(sha1);
                    let set1 = der_set_sorted(vec![mi2_attr, name_attr]);
                    members.push((sha1.to_vec(), der_seq(&[&oct1, &set1])));
                }
                CatalogMemberKind::Flat { sha1, sha256 } => {
                    id_hasher.update(sha256);
                    let mi2_attr = der_attribute(OID_CAT_MEMBERINFO2, &[0x82, 0x00]);
                    let digest_info = der_digest_info_sha256(sha256);
                    let spc = der_seq(&[SPC_CAB_DATA_CAT, &digest_info]);
                    let spc_attr = der_attribute(OID_SPC_INDIRECT_DATA, &spc);

                    let oct256 = der_octet_string(sha256);
                    let set256 =
                        der_set_sorted(vec![mi2_attr.clone(), name_attr.clone(), spc_attr]);
                    members.push((sha256.to_vec(), der_seq(&[&oct256, &set256])));

                    let oct1 = der_octet_string(sha1);
                    let set1 = der_set_sorted(vec![mi2_attr, name_attr]);
                    members.push((sha1.to_vec(), der_seq(&[&oct1, &set1])));
                }
            }
        }
        members.sort_by(|a, b| a.0.cmp(&b.0));

        let mut subjects_body = Vec::new();
        for (_, subject_der) in &members {
            subjects_body.extend_from_slice(subject_der);
        }
        let trusted_subjects = der_tlv(0x30, &subjects_body);

        let cat_list_oid = der_oid(OID_CATALOG_LIST);
        let subject_usage = der_tlv(0x30, &cat_list_oid);
        let list_id_full = id_hasher.finalize();
        let list_identifier = der_octet_string(&list_id_full[..16]);
        let effective_date = der_tlv(0x17, b"260101000000Z");
        let subject_algorithm = der_alg_id(OID_CATALOG_LIST_MEMBER_V2);

        let hwid_lower = hardware_id.to_ascii_lowercase();
        let ext_oid = der_oid(OID_CAT_NAMEVALUE);
        let make_ext = |tag: &str, val: &str| -> Vec<u8> {
            let nv = der_cat_name_value(tag, val);
            let oct = der_octet_string(&nv);
            der_seq(&[&ext_oid, &oct])
        };
        let ext_os_attr = make_ext("OSAttr", "2:10.0");
        let ext_hwid = make_ext("HWID1", &hwid_lower);
        let ext_os = make_ext("OS", os_targets);
        let exts_seq = der_seq(&[&ext_os_attr, &ext_hwid, &ext_os]);
        let ctl_extensions = der_tlv(0xA0, &exts_seq);

        let mut ctl_body = Vec::new();
        for part in [
            &subject_usage[..],
            &list_identifier[..],
            &effective_date[..],
            &subject_algorithm[..],
            &trusted_subjects[..],
            &ctl_extensions[..],
        ] {
            ctl_body.extend_from_slice(part);
        }
        let pkcs7 = self.build_pkcs7_signed_data(OID_CTL, &ctl_body)?;
        fs::write(out_cat, pkcs7)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_fips_180_4_vectors() {
        let empty = Sha1::new();
        assert_eq!(
            empty.finalize(),
            [
                0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60,
                0x18, 0x90, 0xaf, 0xd8, 0x07, 0x09
            ]
        );
        let mut abc = Sha1::new();
        abc.update(b"abc");
        assert_eq!(
            abc.finalize(),
            [
                0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50,
                0xc2, 0x6c, 0x9c, 0xd0, 0xd8, 0x9d
            ]
        );
    }

    #[test]
    fn signs_pe32_plus_idempotently_and_builds_valid_der_catalog() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("ql-pe-sign-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let res = (|| -> io::Result<()> {
            let signer = CodeSigner::from_dir_for_test(&dir)?;
            // Minimal valid PE32+ header + unaligned trailing payload (277 bytes).
            let mut pe = vec![0u8; 277];
            pe[0..2].copy_from_slice(b"MZ");
            pe[0x3C..0x40].copy_from_slice(&64u32.to_le_bytes());
            pe[64..68].copy_from_slice(b"PE\0\0");
            pe[88..90].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+
            pe[260..277].copy_from_slice(b"COFF_SYMBOLS_TAIL");
            let pe_path = dir.join("test.exe");
            fs::write(&pe_path, &pe)?;

            let (sha1_a, sha256_a) = signer.sign_pe_file(&pe_path)?;
            let signed_once = fs::read(&pe_path)?;
            assert_eq!(signed_once.len() % 8, 0);
            let layout_a = parse_pe_layout(&signed_once)?;
            assert_eq!(layout_a.payload_end, 280);
            assert_eq!(
                compute_pe_checksum(&signed_once, layout_a.checksum_offset),
                u32::from_le_bytes(
                    signed_once[layout_a.checksum_offset..layout_a.checksum_offset + 4]
                        .try_into()
                        .unwrap()
                )
            );
            // Re-signing the already-signed PE strips & replaces the signature with identical PE hashes.
            let (sha1_b, sha256_b) = signer.sign_pe_file(&pe_path)?;
            assert_eq!(sha1_a, sha1_b);
            assert_eq!(sha256_a, sha256_b);

            let inf_path = dir.join("QemuLightningGraphics.inf");
            fs::write(&inf_path, b"[Version]\r\nDriverVer=12/31/2026,0.4.0.7\r\n")?;
            let (inf_sha1, inf_sha256) = CodeSigner::hash_flat_file(&inf_path)?;
            let cat_path = dir.join(CAT_FILENAME);
            signer.build_signed_catalog(
                &[
                    CatalogEntry {
                        filename: "test.exe".to_owned(),
                        kind: CatalogMemberKind::Pe {
                            sha1: sha1_a,
                            sha256: sha256_a,
                        },
                    },
                    CatalogEntry {
                        filename: "QemuLightningGraphics.inf".to_owned(),
                        kind: CatalogMemberKind::Flat {
                            sha1: inf_sha1,
                            sha256: inf_sha256,
                        },
                    },
                ],
                INF2CAT_OS_TARGETS,
                HARDWARE_ID,
                &cat_path,
            )?;
            let status = Command::new("openssl")
                .args(["asn1parse", "-inform", "DER", "-in"])
                .arg(&cat_path)
                .stdout(Stdio::null())
                .status()?;
            assert!(status.success());
            Ok(())
        })();
        let _ = fs::remove_dir_all(&dir);
        res
    }
}
