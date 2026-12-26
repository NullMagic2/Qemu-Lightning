//! Module: lightning.direct3d_bridge.generate_requirements
//! Purpose: Extract pinned DXVK device requirements from a clean Git checkout and emit Rust.
//! Created: 2026-10-09
//! Architecture: Delegates parsing and Rust module generation to `lightning_direct3d_bridge::requirements`.

use std::{env, io, path::PathBuf};

use lightning_direct3d_bridge::{
    packaging::fail,
    requirements::{emit_rust_module, extract_from_git_checkout},
};

fn main() -> io::Result<()> {
    let source = PathBuf::from(
        env::args_os()
            .nth(1)
            .ok_or_else(|| fail("Usage: generate_requirements PINNED_DXVK_SOURCE"))?,
    );
    let spec = extract_from_git_checkout(&source)?;
    print!("{}", emit_rust_module(&spec));
    Ok(())
}
