//! Module: lightning.graphics_driver.driver_installer
//! Purpose: Native 64-bit Windows installer binary replacing `Install-QemuLightning.ps1` + `setup.nsi`.
//! Created: 2026-12-25
use lightning_graphics_driver::installer::{self, Options};

fn main() {
    let opts = match Options::parse(std::env::args().skip(1)) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    };
    match installer::run(&opts) {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
    }
}
