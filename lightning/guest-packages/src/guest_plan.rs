//! Module: lightning.guest_packages.guest_plan
//! Purpose: Portable pure-Rust `setup.ini` / `state.ini` / `recovery.ini` store, embedded
//! `QLPKG001` bundle unpacker/exporter, and path/hive/service validators.
//! Created: 2026-12-25
//! Architecture: Replaces `guest/bundle.cpp`, `guest/bundle.hpp`, and `guest/sha256.hpp` by
//! reusing `lightning_protocol::bundle` and `lightning_protocol::sha256` directly.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use lightning_protocol::{
    bundle::{self as proto_bundle, BundleTrailer, MAGIC, MAX_BUNDLE_BYTES, MAX_ENTRIES, MAX_PAYLOAD_BYTES, TRAILER_SIZE},
    sha256,
};

pub const MAX_GUEST_PACKAGES: usize = 64;
pub const MAX_GUEST_FILES: usize = 256;
pub const MAX_INI_NUMBER: u32 = 8192;

/// Validate a Windows-style relative path (accepting `\` or `/`), delegating to
/// `lightning_protocol::bundle::is_safe_package_relative_path`.
pub fn safe_relative_guest_path(path: &str) -> bool {
    if path.is_empty() || path.len() >= 180 || path.starts_with('\\') || path.starts_with('/') {
        return false;
    }
    let normalized = path.replace('\\', "/");
    proto_bundle::is_safe_package_relative_path(&normalized)
}

/// Validate a single Windows service/INF filename component (no separators, no traversal).
pub fn is_valid_component(text: &str) -> bool {
    !text.is_empty()
        && text.len() < 180
        && text != "."
        && text != ".."
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// Validate a private temporary registry hive mount name (`16..=180` ASCII alphanumeric/`-`).
pub fn is_valid_private_hive_mount(mount: &str) -> bool {
    (16..=180).contains(&mount.len())
        && mount
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Normalize a Windows service `ImagePath` against `windows_dir` for boot-service verification.
pub fn normalize_image_path(text: &str, windows_dir: &str) -> String {
    let mut lower = text.to_ascii_lowercase();
    let win_lower = windows_dir.to_ascii_lowercase();
    for prefix in ["\\systemroot\\", "%systemroot%\\"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return format!("{win_lower}\\{rest}");
        }
    }
    if let Some(rest) = lower.strip_prefix("\\??\\") {
        lower = rest.to_owned();
    }
    if lower.starts_with("system32\\") {
        return format!("{win_lower}\\{lower}");
    }
    lower
}

/// Parse a bounded non-negative decimal integer from an INI field (matching `Setup::number`).
pub fn parse_ini_number(text: &str) -> u32 {
    if text.is_empty() || text.len() > 6 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return MAX_INI_NUMBER;
    }
    text.parse::<u32>().unwrap_or(MAX_INI_NUMBER)
}

/// Compute lowercase 64-hex-digit SHA-256 of a regular disk file bounded by `MAX_PAYLOAD_BYTES`.
pub fn digest_file_hex(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_PAYLOAD_BYTES {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    sha256::digest_reader_hex(&mut file).ok()
}

/// Case-insensitive Windows-compatible INI store (`setup.ini`, `state.ini`, `recovery.ini`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IniStore {
    sections: BTreeMap<String, (String, BTreeMap<String, (String, String)>)>,
}

impl IniStore {
    pub fn parse(text: &str) -> Self {
        let mut store = Self::default();
        let mut current = String::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
                current = line[1..line.len() - 1].trim().to_owned();
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                if !current.is_empty() {
                    store.set(&current, k.trim(), v.trim());
                }
            }
        }
        store
    }

    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    pub fn get(&self, section: &str, key: &str) -> String {
        self.sections
            .get(&section.to_ascii_lowercase())
            .and_then(|(_, kv)| kv.get(&key.to_ascii_lowercase()))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        let sec_key = section.to_ascii_lowercase();
        let entry = self
            .sections
            .entry(sec_key)
            .or_insert_with(|| (section.to_owned(), BTreeMap::new()));
        entry
            .1
            .insert(key.to_ascii_lowercase(), (key.to_owned(), value.to_owned()));
    }

    pub fn remove(&mut self, section: &str, key: &str) {
        if let Some((_, kv)) = self.sections.get_mut(&section.to_ascii_lowercase()) {
            kv.remove(&key.to_ascii_lowercase());
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for (orig_sec, kv) in self.sections.values() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("[{orig_sec}]\n"));
            for (orig_key, val) in kv.values() {
                out.push_str(&format!("{orig_key}={val}\n"));
            }
        }
        out
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut file = fs::File::create(path)?;
        file.write_all(self.render().as_bytes())?;
        file.sync_all()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuestFile {
    pub source: String,
    pub hash: String,
    pub destination: String,
    pub previous: Vec<String>,
    pub reboot: bool,
    pub boot_service: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuestDriver {
    pub inf: String,
    pub ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GuestPlan {
    pub files: Vec<GuestFile>,
    pub drivers: Vec<GuestDriver>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandMode {
    Interactive,
    Check,
    Install,
    Resume,
    Rollback,
    Remove,
    Extract,
}

pub fn parse_command_mode(args: &[String]) -> Result<CommandMode, &'static str> {
    if args.is_empty() {
        return Ok(CommandMode::Interactive);
    }
    if args.len() == 1 {
        return match args[0].as_str() {
            "--check" => Ok(CommandMode::Check),
            "--install" => Ok(CommandMode::Install),
            "--resume" => Ok(CommandMode::Resume),
            "--rollback" => Ok(CommandMode::Rollback),
            "--remove" => Ok(CommandMode::Remove),
            "--extract" => Ok(CommandMode::Extract),
            _ => Err("Unsupported command. Use --check, --install, --resume, --rollback or --remove."),
        };
    }
    Err("Unsupported command. Use --check, --install, --resume, --rollback or --remove.")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BundleState {
    Absent,
    Ready,
    Invalid,
}

/// Owned temporary extraction of an embedded `QLPKG001` overlay bundle with RAII cleanup.
pub struct EmbeddedBundle {
    root: Option<PathBuf>,
    files: Vec<PathBuf>,
    directories: Vec<PathBuf>,
}

impl Default for EmbeddedBundle {
    fn default() -> Self {
        Self::new()
    }
}

impl EmbeddedBundle {
    pub fn new() -> Self {
        Self {
            root: None,
            files: Vec::new(),
            directories: Vec::new(),
        }
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Inspect `executable` for a `QLPKG001` trailer, verify the SHA-256 of the entire body
    /// and every embedded file, and unpack to a newly created temp directory.
    pub fn unpack(&mut self, executable: &Path) -> BundleState {
        let Ok(meta) = fs::symlink_metadata(executable) else {
            return BundleState::Invalid;
        };
        if !meta.file_type().is_file() {
            return BundleState::Invalid;
        }
        let total_len = meta.len();
        if (total_len as usize) < TRAILER_SIZE {
            return BundleState::Absent;
        }
        let Ok(mut file) = fs::File::open(executable) else {
            return BundleState::Invalid;
        };
        if file.seek(SeekFrom::End(-(TRAILER_SIZE as i64))).is_err() {
            return BundleState::Invalid;
        }
        let mut trailer_buf = [0u8; TRAILER_SIZE];
        if file.read_exact(&mut trailer_buf).is_err() {
            return BundleState::Invalid;
        }
        if &trailer_buf[..8] != MAGIC {
            return BundleState::Absent;
        }
        let Some(trailer) = BundleTrailer::decode(&trailer_buf) else {
            return BundleState::Invalid;
        };
        let end = total_len - TRAILER_SIZE as u64;
        if trailer.offset < 2
            || trailer.offset > end
            || trailer.size < 4
            || trailer.size > MAX_BUNDLE_BYTES
            || trailer.size != end - trailer.offset
        {
            return BundleState::Invalid;
        }

        // First pass: verify whole-body SHA-256 against trailer.
        if file.seek(SeekFrom::Start(trailer.offset)).is_err() {
            return BundleState::Invalid;
        }
        let Ok(body_digest) = stream_hash_and_copy(&mut file, None, trailer.size) else {
            return BundleState::Invalid;
        };
        if body_digest != trailer.sha256 {
            return BundleState::Invalid;
        }

        // Second pass: read count & extract each verified file.
        if file.seek(SeekFrom::Start(trailer.offset)).is_err() {
            return BundleState::Invalid;
        }
        let mut count_bytes = [0u8; 4];
        if file.read_exact(&mut count_bytes).is_err() {
            return BundleState::Invalid;
        }
        let count = u32::from_le_bytes(count_bytes) as usize;
        if count == 0 || count > MAX_ENTRIES {
            return BundleState::Invalid;
        }

        let temp_base = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut created = None;
        for attempt in 0..64u32 {
            let candidate = temp_base.join(format!("QLPackages-{pid}-{nanos}-{attempt}"));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    created = Some(candidate);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return BundleState::Invalid,
            }
        }
        let Some(root_dir) = created else {
            return BundleState::Invalid;
        };
        self.root = Some(root_dir.clone());

        let mut remaining = trailer.size - 4;
        let mut seen = std::collections::BTreeSet::new();
        let mut has_plan = false;

        for _ in 0..count {
            if remaining < 44 {
                return BundleState::Invalid;
            }
            let mut hdr = [0u8; 44];
            if file.read_exact(&mut hdr).is_err() {
                return BundleState::Invalid;
            }
            remaining -= 44;
            let name_len = u32::from_le_bytes(hdr[0..4].try_into().unwrap()) as u64;
            let file_size = u64::from_le_bytes(hdr[4..12].try_into().unwrap());
            let expected_hash: [u8; 32] = hdr[12..44].try_into().unwrap();
            if name_len == 0
                || name_len >= 180
                || file_size > MAX_PAYLOAD_BYTES
                || name_len > remaining
                || file_size > remaining - name_len
            {
                return BundleState::Invalid;
            }
            let mut name_buf = vec![0u8; name_len as usize];
            if file.read_exact(&mut name_buf).is_err() {
                return BundleState::Invalid;
            }
            let Ok(name_str) = String::from_utf8(name_buf) else {
                return BundleState::Invalid;
            };
            if !safe_relative_guest_path(&name_str) {
                return BundleState::Invalid;
            }
            let identity = name_str.replace('\\', "/").to_ascii_uppercase();
            if !seen.insert(identity.clone()) {
                return BundleState::Invalid;
            }
            if identity == "SETUP.INI" {
                has_plan = true;
            }
            let rel_path = PathBuf::from(name_str.replace('\\', "/"));
            let dest = root_dir.join(&rel_path);
            if let Some(parent) = dest.parent() {
                if !self.create_parents(&root_dir, parent) {
                    return BundleState::Invalid;
                }
            }
            let Ok(mut out_file) = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
            else {
                return BundleState::Invalid;
            };
            self.files.push(dest);
            let Ok(actual_hash) = stream_hash_and_copy(&mut file, Some(&mut out_file), file_size)
            else {
                return BundleState::Invalid;
            };
            if actual_hash != expected_hash || out_file.sync_all().is_err() {
                return BundleState::Invalid;
            }
            remaining -= name_len + file_size;
        }

        if remaining == 0 && has_plan {
            BundleState::Ready
        } else {
            BundleState::Invalid
        }
    }

    fn create_parents(&mut self, root: &Path, dir: &Path) -> bool {
        if dir == root {
            return true;
        }
        let Ok(rel) = dir.strip_prefix(root) else {
            return false;
        };
        let mut cur = root.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            match fs::create_dir(&cur) {
                Ok(()) => self.directories.push(cur.clone()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let Ok(m) = fs::symlink_metadata(&cur) else {
                        return false;
                    };
                    if m.file_type().is_symlink() || !m.file_type().is_dir() {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// Copy verified payloads to a newly created target directory (never overwrites existing paths).
    pub fn export_files(&self, target: &Path) -> bool {
        let Some(root) = self.root.as_ref() else {
            return false;
        };
        if fs::create_dir(target).is_err() {
            return false;
        }
        for dir in &self.directories {
            let Ok(rel) = dir.strip_prefix(root) else {
                return false;
            };
            if fs::create_dir(target.join(rel)).is_err() {
                return false;
            }
        }
        for file in &self.files {
            let Ok(rel) = file.strip_prefix(root) else {
                return false;
            };
            let dst = target.join(rel);
            if dst.exists() || fs::copy(file, &dst).is_err() {
                return false;
            }
        }
        true
    }
}

impl Drop for EmbeddedBundle {
    fn drop(&mut self) {
        for f in self.files.iter().rev() {
            let _ = fs::remove_file(f);
        }
        for d in self.directories.iter().rev() {
            let _ = fs::remove_dir(d);
        }
        if let Some(root) = self.root.take() {
            let _ = fs::remove_dir(root);
        }
    }
}

fn stream_hash_and_copy(
    input: &mut fs::File,
    mut output: Option<&mut fs::File>,
    mut count: u64,
) -> io::Result<[u8; 32]> {
    let mut buf = [0u8; 65536];
    let mut hasher = sha256::Sha256::new();
    while count > 0 {
        let want = (count as usize).min(buf.len());
        input.read_exact(&mut buf[..want])?;
        hasher.update(&buf[..want]);
        if let Some(out) = output.as_mut() {
            out.write_all(&buf[..want])?;
        }
        count -= want as u64;
    }
    Ok(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prepare_executable, Catalog, Package, Payload};

    #[test]
    fn ini_store_roundtrips_case_insensitively() {
        let mut ini = IniStore::parse("[setup]\nschema=1\nOS=windows\n");
        assert_eq!(ini.get("SETUP", "Schema"), "1");
        assert_eq!(ini.get("setup", "os"), "windows");
        ini.set("state", "pending_boot", "12345");
        let reparsed = IniStore::parse(&ini.render());
        assert_eq!(reparsed.get("state", "pending_boot"), "12345");
    }

    #[test]
    fn validates_paths_hive_mounts_and_image_normalization() {
        assert!(safe_relative_guest_path("system32\\drivers\\xhci.sys"));
        assert!(!safe_relative_guest_path("..\\escape.sys"));
        assert!(!safe_relative_guest_path("CON.txt"));
        assert!(is_valid_private_hive_mount("QLPackageRecovery-0123456789abcdef"));
        assert!(!is_valid_private_hive_mount("short"));
        assert!(!is_valid_private_hive_mount("QLPackageRecovery\\bad"));
        assert_eq!(
            normalize_image_path("\\SystemRoot\\System32\\drivers\\xhci.sys", "C:\\ReactOS"),
            "c:\\reactos\\system32\\drivers\\xhci.sys"
        );
        assert_eq!(
            normalize_image_path("system32\\drivers\\disk.sys", "C:\\Windows"),
            "c:\\windows\\system32\\drivers\\disk.sys"
        );
    }

    #[test]
    fn embedded_bundle_unpacks_and_exports_prepared_executable() {
        let root = tempfile::tempdir().unwrap();
        let bytes = b"payload-data-for-guest";
        fs::write(root.path().join("driver.sys"), bytes).unwrap();
        let p = Payload {
            source: "driver.sys".into(),
            sha256: sha256::digest_hex(bytes),
            destination: "system32/drivers/driver.sys".into(),
            previous_sha256: vec![],
            reboot: false,
            boot_service: String::new(),
        };
        let cat = Catalog {
            schema: 1,
            packages: vec![Package {
                id: "demo".into(),
                label: "Demo".into(),
                version: "1".into(),
                os: "reactos".into(),
                arch: "i386".into(),
                requires: vec![],
                required_versions: Default::default(),
                license: Payload {
                    destination: String::new(),
                    ..p.clone()
                },
                files: vec![p],
                drivers: vec![],
            }],
        };
        fs::write(root.path().join("catalog.json"), serde_json::to_vec(&cat).unwrap()).unwrap();
        let stub = root.path().join("stub.exe");
        fs::write(&stub, b"MZfake-stub").unwrap();
        let out_exe = root.path().join("packed.exe");
        prepare_executable(root.path(), &["demo".into()], &stub, &out_exe).unwrap();

        let unpacked_root;
        {
            let mut bundle = EmbeddedBundle::new();
            assert_eq!(bundle.unpack(&out_exe), BundleState::Ready);
            unpacked_root = bundle.root().unwrap().to_path_buf();
            assert!(unpacked_root.join("setup.ini").is_file());
            assert_eq!(
                fs::read(unpacked_root.join("demo/driver.sys")).unwrap(),
                bytes
            );
            let export_dir = root.path().join("exported");
            assert!(bundle.export_files(&export_dir));
            assert_eq!(fs::read(export_dir.join("demo/driver.sys")).unwrap(), bytes);
        }
        // RAII Drop cleaned up the temp extraction directory.
        assert!(!unpacked_root.exists());

        // Plain stub without trailer reports Absent.
        let mut plain = EmbeddedBundle::new();
        assert_eq!(plain.unpack(&stub), BundleState::Absent);
    }
}
