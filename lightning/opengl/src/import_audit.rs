// Module: qemu_lightning.opengl.import_audit
// Purpose: Pure-Rust PE32/PE32+ static import-vs-export auditor replacing audit-reactos-imports.cmake.
// Created: 2026-12-25
// Architecture: Parses PE import/export directories directly without objdump or regex heuristics,
// and hashes every audited module with lightning_protocol::sha256.

use lightning_protocol::sha256::Sha256;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImportedSymbol {
    Name(String),
    Ordinal(u16),
}

impl std::fmt::Display for ImportedSymbol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(name) => f.write_str(name),
            Self::Ordinal(ord) => write!(f, "#{ord}"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PeExports {
    pub names: BTreeSet<String>,
    pub ordinals: BTreeSet<u16>,
}

#[derive(Clone, Debug)]
pub struct AuditFailure {
    pub module: String,
    pub imported_dll: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct AuditReport {
    pub lines: Vec<String>,
    pub failures: Vec<AuditFailure>,
}

#[derive(Clone, Copy)]
struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_size: u32,
    raw_offset: u32,
}

fn read_u16(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64(b: &[u8], off: usize) -> Option<u64> {
    let s = b.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn read_cstr(b: &[u8], off: usize) -> Option<String> {
    let tail = b.get(off..)?;
    let end = tail.iter().position(|&c| c == 0)?;
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

struct PeImage<'a> {
    bytes: &'a [u8],
    is_pe64: bool,
    data_dirs_offset: usize,
    data_dir_count: usize,
    sections: Vec<Section>,
}

impl<'a> PeImage<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        if read_u16(bytes, 0) != Some(0x5a4d) {
            return Err("not a MZ/PE binary".into());
        }
        let pe_off = read_u32(bytes, 60).ok_or("truncated DOS header")? as usize;
        if read_u32(bytes, pe_off) != Some(0x0000_4550) {
            return Err("missing PE signature".into());
        }
        let section_count = read_u16(bytes, pe_off + 6).ok_or("missing section count")? as usize;
        let opt_size = read_u16(bytes, pe_off + 20).ok_or("missing optional size")? as usize;
        let opt_off = pe_off + 24;
        let magic = read_u16(bytes, opt_off).ok_or("missing optional magic")?;
        let (is_pe64, count_off, dirs_off) = match magic {
            0x010b => (false, opt_off + 92, opt_off + 96),
            0x020b => (true, opt_off + 108, opt_off + 112),
            other => return Err(format!("unsupported PE optional magic 0x{other:04x}")),
        };
        let data_dir_count = read_u32(bytes, count_off).ok_or("missing data dir count")? as usize;
        let sec_off = opt_off + opt_size;
        let mut sections = Vec::with_capacity(section_count);
        for i in 0..section_count {
            let base = sec_off + i * 40;
            sections.push(Section {
                virtual_size: read_u32(bytes, base + 8).ok_or("truncated section")?,
                virtual_address: read_u32(bytes, base + 12).ok_or("truncated section")?,
                raw_size: read_u32(bytes, base + 16).ok_or("truncated section")?,
                raw_offset: read_u32(bytes, base + 20).ok_or("truncated section")?,
            });
        }
        Ok(Self {
            bytes,
            is_pe64,
            data_dirs_offset: dirs_off,
            data_dir_count,
            sections,
        })
    }

    fn data_dir(&self, index: usize) -> Option<(u32, u32)> {
        if index >= self.data_dir_count {
            return None;
        }
        let base = self.data_dirs_offset + index * 8;
        let rva = read_u32(self.bytes, base)?;
        let size = read_u32(self.bytes, base + 4)?;
        if rva == 0 || size == 0 {
            None
        } else {
            Some((rva, size))
        }
    }

    fn rva_to_offset(&self, rva: u32) -> Option<usize> {
        for sec in &self.sections {
            let span = sec.virtual_size.max(sec.raw_size);
            if rva >= sec.virtual_address && (rva - sec.virtual_address) < span {
                let delta = (rva - sec.virtual_address) as usize;
                if delta < sec.raw_size as usize {
                    let off = (sec.raw_offset as usize).checked_add(delta)?;
                    if off < self.bytes.len() {
                        return Some(off);
                    }
                }
            }
        }
        None
    }
}

pub fn parse_pe_exports(bytes: &[u8]) -> Result<PeExports, String> {
    let pe = PeImage::parse(bytes)?;
    let mut exports = PeExports::default();
    let Some((export_rva, _)) = pe.data_dir(0) else {
        return Ok(exports);
    };
    let dir_off = pe.rva_to_offset(export_rva).ok_or("unmapped export directory")?;
    let ordinal_base = read_u32(bytes, dir_off + 16).ok_or("truncated export dir")?;
    let num_functions = read_u32(bytes, dir_off + 20).ok_or("truncated export dir")? as usize;
    let num_names = read_u32(bytes, dir_off + 24).ok_or("truncated export dir")? as usize;
    let funcs_rva = read_u32(bytes, dir_off + 28).ok_or("truncated export dir")?;
    let names_rva = read_u32(bytes, dir_off + 32).ok_or("truncated export dir")?;

    if let Some(funcs_off) = pe.rva_to_offset(funcs_rva) {
        for idx in 0..num_functions {
            if let Some(entry_rva) = read_u32(bytes, funcs_off + idx * 4) {
                if entry_rva != 0 {
                    if let Ok(ord) = u16::try_from(ordinal_base.wrapping_add(idx as u32)) {
                        exports.ordinals.insert(ord);
                    }
                }
            }
        }
    }
    if let Some(names_off) = pe.rva_to_offset(names_rva) {
        for idx in 0..num_names {
            if let Some(name_rva) = read_u32(bytes, names_off + idx * 4) {
                if let Some(name_off) = pe.rva_to_offset(name_rva) {
                    if let Some(name) = read_cstr(bytes, name_off) {
                        exports.names.insert(name);
                    }
                }
            }
        }
    }
    Ok(exports)
}

pub fn parse_pe_imports(bytes: &[u8]) -> Result<BTreeMap<String, BTreeSet<ImportedSymbol>>, String> {
    let pe = PeImage::parse(bytes)?;
    let mut imports: BTreeMap<String, BTreeSet<ImportedSymbol>> = BTreeMap::new();
    let Some((import_rva, _)) = pe.data_dir(1) else {
        return Ok(imports);
    };
    let mut desc_off = pe.rva_to_offset(import_rva).ok_or("unmapped import directory")?;
    loop {
        let orig_first_thunk = read_u32(bytes, desc_off).ok_or("truncated import desc")?;
        let name_rva = read_u32(bytes, desc_off + 12).ok_or("truncated import desc")?;
        let first_thunk = read_u32(bytes, desc_off + 16).ok_or("truncated import desc")?;
        if orig_first_thunk == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }
        let dll_name = pe
            .rva_to_offset(name_rva)
            .and_then(|off| read_cstr(bytes, off))
            .ok_or("unmapped import DLL name")?
            .to_ascii_lowercase();
        let entry = imports.entry(dll_name).or_default();
        let thunk_rva = if orig_first_thunk != 0 { orig_first_thunk } else { first_thunk };
        let Some(mut thunk_off) = pe.rva_to_offset(thunk_rva) else {
            return Err("unmapped import thunk table".into());
        };
        let step = if pe.is_pe64 { 8 } else { 4 };
        loop {
            let val = if pe.is_pe64 {
                read_u64(bytes, thunk_off).ok_or("truncated 64-bit thunk")?
            } else {
                read_u32(bytes, thunk_off).ok_or("truncated 32-bit thunk")? as u64
            };
            if val == 0 {
                break;
            }
            let is_ordinal = if pe.is_pe64 {
                (val & (1u64 << 63)) != 0
            } else {
                (val & (1u64 << 31)) != 0
            };
            if is_ordinal {
                entry.insert(ImportedSymbol::Ordinal((val & 0xFFFF) as u16));
            } else {
                let ibn_off = pe.rva_to_offset(val as u32).ok_or("unmapped import-by-name")?;
                let sym = read_cstr(bytes, ibn_off + 2).ok_or("unterminated import name")?;
                entry.insert(ImportedSymbol::Name(sym));
            }
            thunk_off += step;
        }
        desc_off += 20;
    }
    Ok(imports)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn find_case_insensitive(dir: &Path, target_lower: &str) -> Option<std::path::PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().to_ascii_lowercase() == target_lower {
            return Some(entry.path());
        }
    }
    None
}

pub fn audit_package_imports(
    package_dir: &Path,
    system32_dir: &Path,
    arch_label: &str,
    modules: &[String],
) -> Result<AuditReport, String> {
    let mut report = AuditReport {
        lines: vec![
            format!(
                "ReactOS {arch_label} static import audit against installed guest system32 and package DLLs."
            ),
            "Audit checks static PE imports against target DLL exports; it does not prove runtime execution."
                .into(),
        ],
        failures: Vec::new(),
    };
    let mut export_cache: BTreeMap<String, Option<PeExports>> = BTreeMap::new();

    for module_name in modules {
        let module_path = package_dir.join(module_name);
        let module_bytes = fs::read(&module_path)
            .map_err(|e| format!("failed to read {}: {e}", module_path.display()))?;
        report
            .lines
            .push(format!("{module_name} SHA256 {}", sha256_hex(&module_bytes)));
        let imports = parse_pe_imports(&module_bytes)
            .map_err(|e| format!("failed to parse imports of {module_name}: {e}"))?;
        for (dll_lower, symbols) in imports {
            let exports = export_cache.entry(dll_lower.clone()).or_insert_with(|| {
                let candidate = find_case_insensitive(package_dir, &dll_lower)
                    .or_else(|| find_case_insensitive(system32_dir, &dll_lower))?;
                let bytes = fs::read(candidate).ok()?;
                parse_pe_exports(&bytes).ok()
            });
            match exports {
                None => {
                    report.failures.push(AuditFailure {
                        module: module_name.clone(),
                        imported_dll: dll_lower,
                        detail: "missing target DLL".into(),
                    });
                }
                Some(exp) => {
                    let mut missing = Vec::new();
                    for sym in &symbols {
                        let ok = match sym {
                            ImportedSymbol::Name(n) => exp.names.contains(n),
                            ImportedSymbol::Ordinal(o) => exp.ordinals.contains(o),
                        };
                        if !ok {
                            missing.push(sym.to_string());
                        }
                    }
                    if missing.is_empty() {
                        report
                            .lines
                            .push(format!("  {dll_lower}: {} imports OK", symbols.len()));
                    } else {
                        report.failures.push(AuditFailure {
                            module: module_name.clone(),
                            imported_dll: dll_lower,
                            detail: format!("missing exports: {}", missing.join(", ")),
                        });
                    }
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(b: &mut [u8], off: usize, v: u16) {
        b[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(b: &mut [u8], off: usize, v: u32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn build_pe32_with_export(export_name: &str) -> Vec<u8> {
        let mut b = vec![0u8; 0x1000];
        put16(&mut b, 0, 0x5a4d);
        put32(&mut b, 60, 0x80);
        put32(&mut b, 0x80, 0x4550);
        put16(&mut b, 0x84, 0x014c);
        put16(&mut b, 0x86, 1);
        put16(&mut b, 0x94, 0xe0);
        put16(&mut b, 0x98, 0x010b);
        put32(&mut b, 0x98 + 92, 16);
        put32(&mut b, 0x98 + 96, 0x1000); // export RVA
        put32(&mut b, 0x98 + 100, 0x200);
        let sec = 0x98 + 0xe0;
        put32(&mut b, sec + 8, 0xc00);
        put32(&mut b, sec + 12, 0x1000);
        put32(&mut b, sec + 16, 0xc00);
        put32(&mut b, sec + 20, 0x400);
        // Export dir at raw 0x400 (RVA 0x1000)
        put32(&mut b, 0x400 + 16, 1); // ordinal base
        put32(&mut b, 0x400 + 20, 1); // num functions
        put32(&mut b, 0x400 + 24, 1); // num names
        put32(&mut b, 0x400 + 28, 0x1040); // funcs RVA -> raw 0x440
        put32(&mut b, 0x400 + 32, 0x1050); // names RVA -> raw 0x450
        put32(&mut b, 0x400 + 36, 0x1060); // ordinals RVA
        put32(&mut b, 0x440, 0x1100);
        put32(&mut b, 0x450, 0x1070); // name string RVA -> raw 0x470
        let nb = export_name.as_bytes();
        b[0x470..0x470 + nb.len()].copy_from_slice(nb);
        b
    }

    fn build_pe32_with_import(dll_name: &str, sym_name: &str) -> Vec<u8> {
        let mut b = vec![0u8; 0x1000];
        put16(&mut b, 0, 0x5a4d);
        put32(&mut b, 60, 0x80);
        put32(&mut b, 0x80, 0x4550);
        put16(&mut b, 0x84, 0x014c);
        put16(&mut b, 0x86, 1);
        put16(&mut b, 0x94, 0xe0);
        put16(&mut b, 0x98, 0x010b);
        put32(&mut b, 0x98 + 92, 16);
        put32(&mut b, 0x98 + 104, 0x1000); // import RVA
        put32(&mut b, 0x98 + 108, 0x40);
        let sec = 0x98 + 0xe0;
        put32(&mut b, sec + 8, 0xc00);
        put32(&mut b, sec + 12, 0x1000);
        put32(&mut b, sec + 16, 0xc00);
        put32(&mut b, sec + 20, 0x400);
        // Import descriptor at raw 0x400 (RVA 0x1000)
        put32(&mut b, 0x400, 0x1040); // OriginalFirstThunk -> raw 0x440
        put32(&mut b, 0x400 + 12, 0x1060); // Name -> raw 0x460
        put32(&mut b, 0x400 + 16, 0x1040);
        // Thunk array at raw 0x440
        put32(&mut b, 0x440, 0x1080); // ImportByName -> raw 0x480
        put32(&mut b, 0x444, 0);
        let db = dll_name.as_bytes();
        b[0x460..0x460 + db.len()].copy_from_slice(db);
        let sb = sym_name.as_bytes();
        b[0x482..0x482 + sb.len()].copy_from_slice(sb);
        b
    }

    #[test]
    fn synthetic_pe_import_audit_detects_ok_and_missing() {
        let dir = std::env::temp_dir().join(format!("ql-import-audit-{}", std::process::id()));
        let pkg = dir.join("pkg");
        let sys = dir.join("sys32");
        fs::create_dir_all(&pkg).unwrap();
        fs::create_dir_all(&sys).unwrap();

        fs::write(sys.join("KERNEL32.dll"), build_pe32_with_export("CreateFileW")).unwrap();
        fs::write(pkg.join("good.dll"), build_pe32_with_import("kernel32.dll", "CreateFileW")).unwrap();
        fs::write(pkg.join("bad.dll"), build_pe32_with_import("kernel32.dll", "MissingApi")).unwrap();

        let ok = audit_package_imports(&pkg, &sys, "i386", &["good.dll".into()]).unwrap();
        assert!(ok.failures.is_empty());
        assert!(ok.lines.iter().any(|l| l.contains("kernel32.dll: 1 imports OK")));

        let bad = audit_package_imports(&pkg, &sys, "i386", &["bad.dll".into()]).unwrap();
        assert_eq!(bad.failures.len(), 1);
        assert!(bad.failures[0].detail.contains("MissingApi"));

        let _ = fs::remove_dir_all(&dir);
    }
}
