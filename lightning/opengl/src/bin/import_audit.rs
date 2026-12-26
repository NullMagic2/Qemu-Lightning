// Module: qemu_lightning.opengl.import_audit_cli
// Purpose: CLI replacing audit-reactos-imports.cmake for static PE import-vs-export verification.
// Created: 2026-12-25
// Architecture: Thin wrapper over lightning_opengl::import_audit.

use lightning_opengl::import_audit::audit_package_imports;
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("Usage: QemuLightningImportAudit --package DIR --system32 DIR --report FILE [--arch i386|amd64] --module DLL [--module DLL...]");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut package: Option<PathBuf> = None;
    let mut system32: Option<PathBuf> = None;
    let mut report_path: Option<PathBuf> = None;
    let mut arch = String::from("i386");
    let mut modules: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--package" => {
                i += 1;
                package = args.get(i).map(PathBuf::from);
            }
            "--system32" => {
                i += 1;
                system32 = args.get(i).map(PathBuf::from);
            }
            "--report" => {
                i += 1;
                report_path = args.get(i).map(PathBuf::from);
            }
            "--arch" => {
                i += 1;
                if let Some(a) = args.get(i) {
                    arch = a.clone();
                }
            }
            "--module" => {
                i += 1;
                if let Some(m) = args.get(i) {
                    modules.push(m.clone());
                }
            }
            _ => return usage(),
        }
        i += 1;
    }

    let (Some(package), Some(system32), Some(report_path)) = (package, system32, report_path) else {
        return usage();
    };
    if modules.is_empty() {
        modules = vec!["opengl32.dll".into(), "QemuLightningOpenGL.dll".into()];
    }

    match audit_package_imports(&package, &system32, &arch, &modules) {
        Ok(report) => {
            let mut text = report.lines.join("\n");
            text.push('\n');
            if !report.failures.is_empty() {
                text.push_str("\nFAILURES:\n");
                for f in &report.failures {
                    text.push_str(&format!("  {} -> {}: {}\n", f.module, f.imported_dll, f.detail));
                }
            }
            if let Err(e) = std::fs::write(&report_path, &text) {
                eprintln!("Failed to write report {}: {e}", report_path.display());
                return ExitCode::from(1);
            }
            if !report.failures.is_empty() {
                eprintln!("Static PE import audit failed with {} issue(s); see {}", report.failures.len(), report_path.display());
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Static PE import audit error: {err}");
            ExitCode::from(1)
        }
    }
}
