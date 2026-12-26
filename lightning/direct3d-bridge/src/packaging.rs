//! Module: lightning.direct3d_bridge.packaging
//! Purpose: Shared pure-Rust SHA-256, JSON quoting, file inventory, and command helpers
//! for DXVK staging, fixture building, and runtime packaging.
//! Created: 2026-12-25
//! Architecture: Reuses `lightning_protocol::sha256` directly instead of shelling out
//! to `sha256sum`, eliminating duplicated helper functions across all packaging tools.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::Command,
};

use lightning_protocol::sha256;

pub fn fail(message: impl ToString) -> io::Error {
    io::Error::other(message.to_string())
}

pub fn checked_output(command: &mut Command) -> io::Result<String> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(fail(String::from_utf8_lossy(&output.stderr)));
    }
    String::from_utf8(output.stdout).map_err(fail)
}

pub fn git_head_commit(directory: &Path) -> io::Result<String> {
    Ok(checked_output(
        Command::new("git")
            .arg("-C")
            .arg(directory)
            .args(["rev-parse", "HEAD"]),
    )?
    .trim()
    .to_owned())
}

pub fn git_has_modifications(directory: &Path) -> io::Result<bool> {
    let changes = checked_output(
        Command::new("git")
            .arg("-C")
            .arg(directory)
            .args(["diff", "--name-only", "HEAD"]),
    )?;
    Ok(!changes.trim().is_empty())
}

/// Compute lowercase 64-hex-digit SHA-256 of a file using pure-Rust `lightning-protocol`.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    sha256::digest_reader_hex(&mut file)
}

/// Escape and wrap a string as a JSON string literal.
pub fn quote_json(value: &str) -> String {
    let mut result = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if c.is_control() => result.push_str(&format!("\\u{:04x}", c as u32)),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}

/// Copy a regular file, creating parent directories if needed.
pub fn copy_file(input: &Path, output: &Path) -> io::Result<()> {
    if !input.is_file() {
        return Err(fail(format!("Missing input {}", input.display())));
    }
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(input, output)?;
    Ok(())
}

/// Recursively collect regular files under `directory` relative to `root`, rejecting symlinks/special files.
pub fn inventory_regular_files(
    root: &Path,
    directory: &Path,
    files: &mut Vec<PathBuf>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            inventory_regular_files(root, &entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path().strip_prefix(root).map_err(fail)?.to_owned());
        } else {
            return Err(fail("Bundle contains symlink or special file"));
        }
    }
    Ok(())
}

/// Validate a relative manifest path (no backslashes, no ASCII whitespace, no `..`).
pub fn validate_safe_rel_path(path: &Path) -> io::Result<&str> {
    let relative = path.to_str().ok_or_else(|| fail("Non UTF-8 bundle name"))?;
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.split('/').any(|part| part == ".." || part.is_empty())
        || relative
            .bytes()
            .any(|b| b == b'\\' || b.is_ascii_whitespace())
    {
        return Err(fail(format!("Unsafe manifest path: {relative}")));
    }
    Ok(relative)
}

/// Build and verify a `SHA256SUMS` file covering every regular file in `destination`.
pub fn write_and_verify_sha256sums(destination: &Path) -> io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    inventory_regular_files(destination, destination, &mut files)?;
    files.sort();
    let mut entries = Vec::with_capacity(files.len());
    let mut sums = String::new();
    for file in &files {
        let relative = validate_safe_rel_path(file)?.to_owned();
        let digest = sha256_file(&destination.join(file))?;
        sums.push_str(&format!("{digest}  {relative}\n"));
        entries.push((relative, digest));
    }
    fs::write(destination.join("SHA256SUMS"), &sums)?;
    // Independently re-verify every entry against disk without external tools.
    for (relative, expected) in &entries {
        let actual = sha256_file(&destination.join(relative))?;
        if actual != *expected {
            return Err(fail(format!("SHA256SUMS verification failed for {relative}")));
        }
    }
    Ok(entries)
}

/// Extract a unique scalar JSON line from pretty-printed acceptance report evidence.
pub fn report_scalar<'a>(report: &'a str, field: &str) -> Option<&'a str> {
    let prefix = format!("\"{field}\":");
    let mut values = report
        .lines()
        .filter_map(|line| line.trim().strip_prefix(&prefix))
        .map(|value| value.trim().trim_end_matches(',').trim());
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_quoting_escapes_control_and_quotes() {
        assert_eq!(quote_json("a\"b\\c\n\t"), "\"a\\\"b\\\\c\\n\\t\"");
    }

    #[test]
    fn safe_rel_path_rejects_traversal_and_whitespace() {
        assert_eq!(
            validate_safe_rel_path(Path::new("x86/d3d8.dll")).unwrap(),
            "x86/d3d8.dll"
        );
        assert!(validate_safe_rel_path(Path::new("../escape")).is_err());
        assert!(validate_safe_rel_path(Path::new("bad path")).is_err());
        assert!(validate_safe_rel_path(Path::new("x86\\d3d8.dll")).is_err());
    }

    #[test]
    fn write_and_verify_sha256sums_works_pure_rust() {
        let dir = std::env::temp_dir().join(format!(
            "ql-d3d-bridge-sums-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), b"abc").unwrap();
        fs::write(dir.join("sub/b.txt"), b"").unwrap();
        let entries = write_and_verify_sha256sums(&dir).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0],
            (
                "a.txt".to_owned(),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned()
            )
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_scalar_extracts_unique_fields() {
        let doc = "{\n  \"NativeWindows\": true,\n  \"Exit\": 0,\n  \"TimedOut\": false\n}\n";
        assert_eq!(report_scalar(doc, "NativeWindows"), Some("true"));
        assert_eq!(report_scalar(doc, "Exit"), Some("0"));
        assert_eq!(report_scalar(doc, "Missing"), None);
    }
}
