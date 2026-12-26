//! Module: lightning.tools.contract
//! Purpose: Write `include/hw/lightning/lightning-memory.h` deterministically from `lightning_contracts`.
//! Created: 2026-10-08
use lightning_contracts::header_emit;
use std::{fs, io, path::Path};

pub fn write_if_changed(path: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(path).ok().as_deref() != Some(text) {
        fs::write(path, text)?;
    }
    Ok(())
}

pub fn generate(source: &Path) -> io::Result<()> {
    let mut text = String::new();
    header_emit::emit_lightning_memory_h(&mut text).map_err(io::Error::other)?;
    write_if_changed(&source.join("include/hw/lightning/lightning-memory.h"), &text)
}
