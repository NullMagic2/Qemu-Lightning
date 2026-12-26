//! Module: lightning.display.build
//! Purpose: Link libepoxy when the `opengl` feature is enabled for Cargo builds/tests.
//! Created: 2026-12-25

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_OPENGL");
    if std::env::var_os("CARGO_FEATURE_OPENGL").is_some() {
        println!("cargo:rustc-link-lib=epoxy");
    }
}
