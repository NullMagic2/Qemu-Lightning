// Module: qemu_lightning.opengl.icd_validation
// Purpose: Pure-Rust PE32/PE32+ OpenGL ICD validation, hardware ID matching, and lossless QLGI backup codec.
// Created: 2026-12-25
// Architecture: Replaces icd_validation.{hpp,cpp} and icd_validation_tests.cpp with bounded CPU-only Rust.

pub const MAXIMUM_VALUE_BYTES: usize = 65_536;
pub const MAXIMUM_BACKUP_BYTES: usize = 1_048_576;
pub const MAXIMUM_MODULE_BYTES: usize = 134_217_728;

const MAXIMUM_SECTIONS: usize = 96;
const MAXIMUM_EXPORTS: usize = 4096;
const MAXIMUM_EXPORT_NAME: usize = 256;
const BACKUP_MAGIC: u32 = 0x494c_4751; // "QLGI"
const BACKUP_SCHEMA: u32 = 1;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;

pub const REQUIRED_ICD_EXPORTS: [&str; 18] = [
    "DrvCopyContext",
    "DrvCreateContext",
    "DrvCreateLayerContext",
    "DrvDeleteContext",
    "DrvDescribeLayerPlane",
    "DrvDescribePixelFormat",
    "DrvGetLayerPaletteEntries",
    "DrvGetProcAddress",
    "DrvRealizeLayerPalette",
    "DrvReleaseContext",
    "DrvSetCallbackProcs",
    "DrvSetContext",
    "DrvSetLayerPaletteEntries",
    "DrvSetPixelFormat",
    "DrvShareLists",
    "DrvSwapBuffers",
    "DrvSwapLayerBuffers",
    "DrvValidateVersion",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Architecture {
    X86 = 0x014c,
    Amd64 = 0x8664,
}

impl Architecture {
    pub const fn native() -> Self {
        if std::mem::size_of::<usize>() == 8 {
            Self::Amd64
        } else {
            Self::X86
        }
    }

    pub const fn optional_magic(self) -> u16 {
        match self {
            Self::X86 => 0x010b,
            Self::Amd64 => 0x020b,
        }
    }

    pub const fn minimum_optional_size(self) -> usize {
        match self {
            Self::X86 => 96,
            Self::Amd64 => 112,
        }
    }

    pub const fn directory_count_offset(self) -> usize {
        match self {
            Self::X86 => 92,
            Self::Amd64 => 108,
        }
    }

    pub const fn export_directory_offset(self) -> usize {
        match self {
            Self::X86 => 96,
            Self::Amd64 => 112,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegistryValue {
    pub exists: bool,
    pub value_type: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backup {
    pub phase: u32,
    pub owned_path: Vec<u16>,
    pub digest: [u8; 32],
    pub original: [RegistryValue; 3],
}

#[derive(Clone, Copy)]
struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_size: u32,
    raw_offset: u32,
    characteristics: u32,
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn rva_to_offset(sections: &[Section], rva: u32, size: usize, file_size: usize) -> Option<usize> {
    for section in sections {
        let mapped = section.virtual_size.max(section.raw_size);
        if rva < section.virtual_address {
            continue;
        }
        let delta = (rva - section.virtual_address) as usize;
        if delta >= mapped as usize || size > (section.raw_size as usize).saturating_sub(delta) {
            return None;
        }
        let offset = (section.raw_offset as usize).checked_add(delta)?;
        if offset.checked_add(size)? > file_size {
            return None;
        }
        return Some(offset);
    }
    None
}

fn executable_rva(sections: &[Section], rva: u32) -> bool {
    sections.iter().any(|section| {
        let mapped = section.virtual_size.max(section.raw_size);
        rva >= section.virtual_address
            && (rva - section.virtual_address) < mapped
            && (section.characteristics & IMAGE_SCN_MEM_EXECUTE) != 0
    })
}

struct ParsedPe {
    optional_offset: usize,
    optional_size: usize,
    sections: Vec<Section>,
}

fn parse_pe_headers(file: &[u8], architecture: Architecture) -> Option<ParsedPe> {
    if file.is_empty() || file.len() > MAXIMUM_MODULE_BYTES {
        return None;
    }
    if read_u16(file, 0)? != 0x5a4d {
        return None;
    }
    let pe_offset = read_u32(file, 60)? as usize;
    if read_u32(file, pe_offset)? != 0x0000_4550 {
        return None;
    }
    let machine = read_u16(file, pe_offset.checked_add(4)?)?;
    let section_count = read_u16(file, pe_offset.checked_add(6)?)? as usize;
    let optional_size = read_u16(file, pe_offset.checked_add(20)?)? as usize;
    let characteristics = read_u16(file, pe_offset.checked_add(22)?)?;
    if machine != architecture as u16
        || section_count == 0
        || section_count > MAXIMUM_SECTIONS
        || optional_size < architecture.minimum_optional_size()
        || (characteristics & 0x2000) == 0
    {
        return None;
    }
    let optional_offset = pe_offset.checked_add(24)?;
    let section_table = optional_offset.checked_add(optional_size)?;
    let section_bytes = section_count.checked_mul(40)?;
    if section_table.checked_add(section_bytes)? > file.len() {
        return None;
    }
    if read_u16(file, optional_offset)? != architecture.optional_magic() {
        return None;
    }

    let mut sections = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let base = section_table + index * 40;
        let virtual_size = read_u32(file, base + 8)?;
        let virtual_address = read_u32(file, base + 12)?;
        let raw_size = read_u32(file, base + 16)?;
        let raw_offset = read_u32(file, base + 20)?;
        let flags = read_u32(file, base + 36)?;
        let end = (raw_offset as usize).checked_add(raw_size as usize)?;
        if end > file.len() {
            return None;
        }
        sections.push(Section {
            virtual_address,
            virtual_size,
            raw_size,
            raw_offset,
            characteristics: flags,
        });
    }
    Some(ParsedPe {
        optional_offset,
        optional_size,
        sections,
    })
}

pub fn validate_pe_architecture(file: &[u8], architecture: Architecture) -> bool {
    parse_pe_headers(file, architecture).is_some()
}

pub fn validate_icd(file: &[u8], architecture: Architecture) -> bool {
    let Some(pe) = parse_pe_headers(file, architecture) else {
        return false;
    };
    let export_dir_entry = architecture.export_directory_offset();
    if pe.optional_size < export_dir_entry + 8 {
        return false;
    }
    let Some(directory_count) = read_u32(file, pe.optional_offset + architecture.directory_count_offset()) else {
        return false;
    };
    if directory_count == 0 {
        return false;
    }
    let Some(export_rva) = read_u32(file, pe.optional_offset + export_dir_entry) else {
        return false;
    };
    let Some(export_size) = read_u32(file, pe.optional_offset + export_dir_entry + 4) else {
        return false;
    };
    if export_rva == 0 || export_size < 40 {
        return false;
    }
    let Some(export_offset) = rva_to_offset(&pe.sections, export_rva, 40, file.len()) else {
        return false;
    };
    let (Some(function_count), Some(name_count), Some(functions_rva), Some(names_rva), Some(ordinals_rva)) = (
        read_u32(file, export_offset + 20),
        read_u32(file, export_offset + 24),
        read_u32(file, export_offset + 28),
        read_u32(file, export_offset + 32),
        read_u32(file, export_offset + 36),
    ) else {
        return false;
    };
    let function_count = function_count as usize;
    let name_count = name_count as usize;
    if function_count == 0
        || name_count == 0
        || function_count > MAXIMUM_EXPORTS
        || name_count > MAXIMUM_EXPORTS
    {
        return false;
    }
    let (Some(functions_offset), Some(names_offset), Some(ordinals_offset)) = (
        rva_to_offset(&pe.sections, functions_rva, function_count * 4, file.len()),
        rva_to_offset(&pe.sections, names_rva, name_count * 4, file.len()),
        rva_to_offset(&pe.sections, ordinals_rva, name_count * 2, file.len()),
    ) else {
        return false;
    };

    let export_end = match export_rva.checked_add(export_size) {
        Some(end) => end,
        None => return false,
    };

    let mut found_mask: u32 = 0;
    for index in 0..name_count {
        let Some(name_rva) = read_u32(file, names_offset + index * 4) else {
            return false;
        };
        let Some(ordinal) = read_u16(file, ordinals_offset + index * 2) else {
            return false;
        };
        if (ordinal as usize) >= function_count {
            return false;
        }
        let Some(name_offset) = rva_to_offset(&pe.sections, name_rva, 1, file.len()) else {
            return false;
        };
        let Some(target_rva) = read_u32(file, functions_offset + (ordinal as usize) * 4) else {
            return false;
        };
        let max_len = MAXIMUM_EXPORT_NAME.min(file.len() - name_offset);
        let name_slice = &file[name_offset..name_offset + max_len];
        let Some(nul_pos) = name_slice.iter().position(|&b| b == 0) else {
            return false;
        };
        let Ok(name) = std::str::from_utf8(&name_slice[..nul_pos]) else {
            continue;
        };
        if let Some(req_index) = REQUIRED_ICD_EXPORTS.iter().position(|&req| req == name) {
            // Reject forwarded exports (target RVA inside export directory) or non-executable targets.
            if target_rva == 0
                || (target_rva >= export_rva && target_rva < export_end)
                || !executable_rva(&pe.sections, target_rva)
            {
                return false;
            }
            found_mask |= 1u32 << req_index;
        }
    }

    found_mask == (1u32 << REQUIRED_ICD_EXPORTS.len()) - 1
}

pub fn validate_amd64_icd(file: &[u8]) -> bool {
    validate_icd(file, Architecture::Amd64)
}

pub fn decode_string(bytes: &[u8]) -> Option<Vec<u16>> {
    if bytes.len() < 2 || (bytes.len() % 2) != 0 || bytes.len() > MAXIMUM_VALUE_BYTES {
        return None;
    }
    let count = bytes.len() / 2;
    let mut text = Vec::with_capacity(count - 1);
    for index in 0..count {
        let code_unit = u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
        if index + 1 == count {
            if code_unit != 0 {
                return None;
            }
        } else {
            if code_unit == 0 {
                return None;
            }
            text.push(code_unit);
        }
    }
    Some(text)
}

pub fn lightning_hardware_ids(bytes: &[u8]) -> bool {
    const EXPECTED: &[u8] = b"PCI\\VEN_1234&DEV_11F1";
    if bytes.len() < 4 || (bytes.len() % 2) != 0 || bytes.len() > MAXIMUM_VALUE_BYTES {
        return false;
    }
    let count = bytes.len() / 2;
    let unit = |i: usize| u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]);
    if unit(count - 1) != 0 || unit(count - 2) != 0 {
        return false;
    }
    let mut index = 0;
    let mut matched = false;
    while index < count && unit(index) != 0 {
        let start = index;
        while index < count && unit(index) != 0 {
            index += 1;
        }
        if index >= count {
            return false;
        }
        let len = index - start;
        if len >= EXPECTED.len() {
            let prefix_matches = EXPECTED.iter().enumerate().all(|(i, &b)| {
                let c = unit(start + i);
                c <= 0x7F && (c as u8).to_ascii_uppercase() == b
            });
            if prefix_matches && (len == EXPECTED.len() || unit(start + EXPECTED.len()) == b'&' as u16) {
                matched = true;
            }
        }
        index += 1;
    }
    matched
}

pub fn encode_backup(input: &Backup) -> Option<Vec<u8>> {
    if input.phase > 1
        || input.owned_path.is_empty()
        || input.owned_path.len() * 2 > MAXIMUM_VALUE_BYTES
        || input.owned_path.contains(&0)
    {
        return None;
    }
    let mut output = Vec::with_capacity(64 + input.owned_path.len() * 2);
    output.extend_from_slice(&BACKUP_MAGIC.to_le_bytes());
    output.extend_from_slice(&BACKUP_SCHEMA.to_le_bytes());
    output.extend_from_slice(&input.phase.to_le_bytes());
    output.extend_from_slice(&(input.owned_path.len() as u32).to_le_bytes());
    output.extend_from_slice(&input.digest);
    for &unit in &input.owned_path {
        output.extend_from_slice(&unit.to_le_bytes());
    }
    for value in &input.original {
        if value.exists && value.data.len() > MAXIMUM_VALUE_BYTES {
            return None;
        }
        output.push(u8::from(value.exists));
        let vtype = if value.exists { value.value_type } else { 0 };
        let vlen = if value.exists { value.data.len() as u32 } else { 0 };
        output.extend_from_slice(&vtype.to_le_bytes());
        output.extend_from_slice(&vlen.to_le_bytes());
        if value.exists {
            output.extend_from_slice(&value.data);
        }
    }
    if output.len() > MAXIMUM_BACKUP_BYTES {
        return None;
    }
    Some(output)
}

pub fn decode_backup(input: &[u8]) -> Option<Backup> {
    if input.len() < 48 || input.len() > MAXIMUM_BACKUP_BYTES {
        return None;
    }
    let magic = read_u32(input, 0)?;
    let schema = read_u32(input, 4)?;
    let phase = read_u32(input, 8)?;
    let path_units = read_u32(input, 12)? as usize;
    if magic != BACKUP_MAGIC
        || schema != BACKUP_SCHEMA
        || phase > 1
        || path_units == 0
        || path_units.checked_mul(2)? > MAXIMUM_VALUE_BYTES
    {
        return None;
    }
    let mut digest = [0u8; 32];
    digest.copy_from_slice(input.get(16..48)?);
    let mut cursor = 48usize;
    let path_bytes = path_units * 2;
    let path_slice = input.get(cursor..cursor.checked_add(path_bytes)?)?;
    cursor += path_bytes;
    let mut owned_path = Vec::with_capacity(path_units);
    for chunk in path_slice.chunks_exact(2) {
        let unit = u16::from_le_bytes([chunk[0], chunk[1]]);
        if unit == 0 {
            return None;
        }
        owned_path.push(unit);
    }

    let mut original = [
        RegistryValue::default(),
        RegistryValue::default(),
        RegistryValue::default(),
    ];
    for slot in &mut original {
        let exists_byte = *input.get(cursor)?;
        if exists_byte > 1 {
            return None;
        }
        let vtype = read_u32(input, cursor + 1)?;
        let vlen = read_u32(input, cursor + 5)? as usize;
        cursor += 9;
        if exists_byte == 0 {
            if vtype != 0 || vlen != 0 {
                return None;
            }
            *slot = RegistryValue::default();
        } else {
            if vlen > MAXIMUM_VALUE_BYTES {
                return None;
            }
            let data = input.get(cursor..cursor.checked_add(vlen)?)?.to_vec();
            cursor += vlen;
            *slot = RegistryValue {
                exists: true,
                value_type: vtype,
                data,
            };
        }
    }
    if cursor != input.len() {
        return None;
    }
    Some(Backup {
        phase,
        owned_path,
        digest,
        original,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set16(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn set32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn utf16_bytes(units: &[u16]) -> Vec<u8> {
        let mut out = Vec::with_capacity(units.len() * 2);
        for &u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    fn str_to_u16_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn amd64_icd_fixture() -> Vec<u8> {
        let mut bytes = vec![0u8; 0x3400];
        set16(&mut bytes, 0, 0x5a4d);
        set32(&mut bytes, 60, 0x80);
        set32(&mut bytes, 0x80, 0x4550);
        set16(&mut bytes, 0x84, 0x8664);
        set16(&mut bytes, 0x86, 1);
        set16(&mut bytes, 0x94, 0xf0);
        set16(&mut bytes, 0x96, 0x2022);
        set16(&mut bytes, 0x98, 0x020b);
        set32(&mut bytes, 0x98 + 32, 0x1000);
        set32(&mut bytes, 0x98 + 36, 0x200);
        set32(&mut bytes, 0x98 + 56, 0x4000);
        set32(&mut bytes, 0x98 + 60, 0x400);
        set32(&mut bytes, 0x98 + 108, 16);
        set32(&mut bytes, 0x98 + 112, 0x1100);
        set32(&mut bytes, 0x98 + 116, 0x800);
        set32(&mut bytes, 0x188 + 8, 0x3000);
        set32(&mut bytes, 0x188 + 12, 0x1000);
        set32(&mut bytes, 0x188 + 16, 0x3000);
        set32(&mut bytes, 0x188 + 20, 0x400);
        set32(&mut bytes, 0x188 + 36, 0x6000_0020);
        let n = REQUIRED_ICD_EXPORTS.len() as u32;
        set32(&mut bytes, 0x500 + 20, n);
        set32(&mut bytes, 0x500 + 24, n);
        set32(&mut bytes, 0x500 + 28, 0x1180);
        set32(&mut bytes, 0x500 + 32, 0x1200);
        set32(&mut bytes, 0x500 + 36, 0x1280);
        let mut cursor = 0x700usize;
        for (index, name) in REQUIRED_ICD_EXPORTS.iter().enumerate() {
            set32(&mut bytes, 0x580 + index * 4, 0x2000 + (index as u32) * 16);
            set32(&mut bytes, 0x600 + index * 4, (cursor + 0xc00) as u32);
            set16(&mut bytes, 0x680 + index * 2, index as u16);
            let nb = name.as_bytes();
            bytes[cursor..cursor + nb.len()].copy_from_slice(nb);
            bytes[cursor + nb.len()] = 0;
            cursor += nb.len() + 1;
        }
        bytes
    }

    #[test]
    fn pe64_icd_validation_and_adversarial_mutations() {
        let valid = amd64_icd_fixture();
        assert!(validate_amd64_icd(&valid));
        for len in 0..valid.len() {
            assert!(!validate_amd64_icd(&valid[..len]), "truncated len {len}");
        }
        let invalid_fields: [(usize, u32); 8] = [
            (60, 0xffff_fff0),
            (0x98 + 112, 0xffff_fff0),
            (0x98 + 116, 1),
            (0x188 + 16, 0x4000_0000),
            (0x500 + 20, 0xffff_ffff),
            (0x500 + 32, 0xffff_fff0),
            (0x580, 0x1100), // forwarded into export dir
            (0x188 + 36, 0x4000_0020), // non-executable section
        ];
        for (offset, val) in invalid_fields {
            let mut malformed = valid.clone();
            set32(&mut malformed, offset, val);
            assert!(!validate_amd64_icd(&malformed), "field {offset:#x}");
        }
        let mut malformed = valid.clone();
        set16(&mut malformed, 0x84, 0x014c);
        assert!(!validate_amd64_icd(&malformed));

        malformed = valid.clone();
        set16(&mut malformed, 0x98, 0x010b);
        assert!(!validate_amd64_icd(&malformed));

        malformed = valid.clone();
        set16(&mut malformed, 0x86, 97);
        assert!(!validate_amd64_icd(&malformed));

        malformed = valid.clone();
        set16(&mut malformed, 0x680, 0xffff);
        assert!(!validate_amd64_icd(&malformed));

        malformed = valid.clone();
        set32(&mut malformed, 0x600 + 4, 0x1300); // duplicate name misses required export
        assert!(!validate_amd64_icd(&malformed));
    }

    #[test]
    fn pe32_wow64_icd_validation() {
        let mut x86 = amd64_icd_fixture();
        let optional = 0x98;
        set16(&mut x86, 0x84, 0x014c);
        set16(&mut x86, optional, 0x010b);
        set32(&mut x86, optional + 92, 16);
        set32(&mut x86, optional + 96, 0x1100);
        set32(&mut x86, optional + 100, 0x800);
        assert!(validate_icd(&x86, Architecture::X86));
        assert!(!validate_icd(&x86, Architecture::Amd64));
        assert!(validate_pe_architecture(&x86, Architecture::X86));
        assert!(!validate_pe_architecture(&x86, Architecture::Amd64));

        let amd64 = amd64_icd_fixture();
        assert!(!validate_icd(&amd64, Architecture::X86));
        for len in 0..x86.len() {
            assert!(!validate_icd(&x86[..len], Architecture::X86));
        }
        set32(&mut x86, optional + 96, 0xffff_fff0);
        assert!(!validate_icd(&x86, Architecture::X86));
    }

    #[test]
    fn hardware_ids_utf16_and_backup_codec() {
        let hw_units: Vec<u16> = "PCI\\VEN_1234&DEV_11F1&SUBSYS_00000000\0OTHER\0\0"
            .encode_utf16()
            .collect();
        let hw = utf16_bytes(&hw_units);
        assert!(lightning_hardware_ids(&hw));
        let lower = utf16_bytes(&"pci\\ven_1234&dev_11f1\0\0".encode_utf16().collect::<Vec<_>>());
        assert!(lightning_hardware_ids(&lower));
        let collision = utf16_bytes(&"PCI\\VEN_1234&DEV_11F11\0\0".encode_utf16().collect::<Vec<_>>());
        assert!(!lightning_hardware_ids(&collision));
        for len in 0..hw.len() {
            assert!(!lightning_hardware_ids(&hw[..len]));
        }

        let path_str = "C:\\Program Files\\Lightning\\QemuLightningOpenGL.dll";
        let path_u16: Vec<u16> = path_str.encode_utf16().collect();
        let text = utf16_bytes(&str_to_u16_nul(path_str));
        assert_eq!(decode_string(&text), Some(path_u16.clone()));
        assert!(decode_string(&text[..text.len() - 1]).is_none());
        assert!(decode_string(&text[..text.len() - 2]).is_none());
        let mut embedded = text.clone();
        embedded[4] = 0;
        embedded[5] = 0;
        assert!(decode_string(&embedded).is_none());

        let mut backup = Backup {
            phase: 0,
            owned_path: path_u16,
            digest: [0xa7; 32],
            original: [
                RegistryValue { exists: false, value_type: 0, data: Vec::new() },
                RegistryValue { exists: true, value_type: 3, data: vec![0, 1, 0, 0xff, 0] },
                RegistryValue { exists: true, value_type: 0, data: Vec::new() },
            ],
        };
        let mut encoded = Vec::new();
        for phase in 0..=1u32 {
            backup.phase = phase;
            encoded = encode_backup(&backup).expect("encode backup");
            let restored = decode_backup(&encoded).expect("decode backup");
            assert_eq!(restored, backup);
            for len in 0..encoded.len() {
                assert!(decode_backup(&encoded[..len]).is_none());
            }
        }
        for (offset, val) in [(0usize, 0u32), (4, 2), (8, 2), (12, 0xffff_ffff)] {
            let mut malformed = encoded.clone();
            set32(&mut malformed, offset, val);
            assert!(decode_backup(&malformed).is_none());
        }
        encoded.push(0);
        assert!(decode_backup(&encoded).is_none());
        backup.original[1].data.resize(MAXIMUM_VALUE_BYTES + 1, 0);
        assert!(encode_backup(&backup).is_none());
    }
}
