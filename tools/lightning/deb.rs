//! Module: lightning.tools.deb
//! Purpose: Assemble an Ubuntu 26.04 amd64 package from verified published binaries.
//! Created: 2026-10-09
//! Architecture: Private runtime paths; packaging never includes machine data or build scratch.
use crate::{
    build::{checked, publish},
    layout::{reject_symlink, Layout},
};
use std::{
    fs, io,
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    process::Command,
};
const VERSION: &str = "0.4.0-27";
/// HexTk opens these when it runs, so they are invisible to dpkg-shlibdeps.
const HEXTK_LIBRARIES: &str = "libvulkan1, libwayland-client0, libwayland-cursor0, libwayland-egl1, libxkbcommon0, libegl1, libgl1, libgles2, fontconfig, fonts-noto-core";
const GUEST_TOOLS: [&str; 4] = [
    "QemuTransfers.exe",
    "QemuGuestSetup.exe",
    "GuestPackageSetup-amd64.exe",
    "GuestPackageSetup-i386.exe",
];
fn tree(source: &Path, destination: &Path) -> io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;

        if kind.is_dir() {
            tree(&entry.path(), &target)?;
        } else if kind.is_symlink() {
            let link = fs::read_link(entry.path())?;

            if link.is_absolute() {
                return Err(io::Error::other("Package contains an absolute symlink"));
            }
            symlink(link, target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
            let mode = fs::metadata(&target)?.permissions().mode();
            let normalized = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
            fs::set_permissions(&target, fs::Permissions::from_mode(normalized))?;
        }
    }
    Ok(())
}
fn normalize_modes(dir: &Path) -> io::Result<()> {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            normalize_modes(&path)?;
        } else if kind.is_file() {
            let mode = fs::metadata(&path)?.permissions().mode();
            let normalized = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
            fs::set_permissions(&path, fs::Permissions::from_mode(normalized))?;
        }
    }
    Ok(())
}

pub fn build(layout: &Layout) -> io::Result<()> {
    let os = fs::read_to_string("/etc/os-release")?;

    if !os.lines().any(|line| line == "ID=ubuntu")
        || !os.lines().any(|line| line == "VERSION_ID=\"26.04\"")
    {
        return Err(io::Error::other("Build this package on Ubuntu 26.04"));
    }
    for file in [
        "bin/qemu-system-x86_64",
        "bin/qemu-img",
        "bin/qemu-lightning-manager",
        "bin/lightning-venus-host",
        crate::network::BINARY,
        "share/qemu-lightning/QemuTransfers.exe",
        "share/qemu-lightning/QemuGuestSetup.exe",
    ] {
        if !layout.binaries.join(file).is_file() {
            return Err(io::Error::other(format!("Build {file} before packaging")));
        }
    }
    let staging = layout.scratch.join("debian");
    reject_symlink(&staging)?;
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;
    let root = staging.join("root");
    let runtime = root.join("usr/lib/qemu-lightning");

    for directory in [
        "bin",
        "lib/lightning-venus",
        "photo-codecs",
        "share/qemu",
        "share/qemu-lightning",
        "share/icons",
        "share/licenses",
        "share/lightning",
        "share/lightning-vulkan",
        "tools",
    ] {
        // tools contains only the published renderer server, never compiler toolchains.
        if directory == "tools" {
            fs::create_dir_all(runtime.join("tools"))?;
            fs::copy(
                layout.binaries.join("tools/virgl_render_server"),
                runtime.join("tools/virgl_render_server"),
            )?;
        } else if directory == "share/qemu-lightning" {
            // Only the guest tools and signed flat driver ship; experimental graphics builds
            // published next to them are validation inputs, not part of the package.
            fs::create_dir_all(runtime.join(directory))?;
            for name in GUEST_TOOLS {
                fs::copy(
                    layout.binaries.join(directory).join(name),
                    runtime.join(directory).join(name),
                )?;
            }
            let driver = layout.binaries.join(directory).join("driver");
            if driver.is_dir() {
                tree(&driver, &runtime.join(directory).join("driver"))?;
            }
            let packages = layout.binaries.join(directory).join("guest-packages");
            if packages.is_dir() {
                tree(&packages, &runtime.join(directory).join("guest-packages"))?;
            }
        } else if matches!(
            directory,
            "photo-codecs" | "share/lightning" | "share/lightning-vulkan"
        ) {
            let src = layout.binaries.join(directory);
            if src.is_dir() {
                tree(&src, &runtime.join(directory))?;
            }
        } else {
            tree(&layout.binaries.join(directory), &runtime.join(directory))?;
        }
    }
    if !runtime.join("bin/qemu-lightning").exists() {
        symlink("qemu-lightning-manager", runtime.join("bin/qemu-lightning"))?;
    }
    let udev_dir = root.join("usr/lib/udev/rules.d");
    fs::create_dir_all(&udev_dir)?;
    fs::write(
        udev_dir.join("60-qemu-lightning-usb.rules"),
        "# Grant the active local desktop session read/write access to non-hub USB devices\n# so Qemu-Lightning can pass them through to virtual machines without root.\nSUBSYSTEM==\"usb\", ENV{DEVTYPE}==\"usb_device\", ATTR{bDeviceClass}!=\"09\", TAG+=\"uaccess\"\n",
    )?;
    fs::create_dir_all(root.join("usr/bin"))?;
    let launcher = root.join("usr/bin/qemu-lightning");
    fs::write(&launcher,"#!/bin/sh\nset -eu\nif [ -d /usr/lib/qemu-lightning/photo-codecs ]; then\n    LIBHEIF_PLUGIN_PATH=\"/usr/lib/qemu-lightning/photo-codecs:${LIBHEIF_PLUGIN_PATH:-/usr/lib/x86_64-linux-gnu/libheif/plugins}\"\n    export LIBHEIF_PLUGIN_PATH\nfi\ndata_root=${XDG_DATA_HOME:-\"$HOME/.local/share\"}\nexec /usr/lib/qemu-lightning/bin/qemu-lightning-manager --binaries /usr/lib/qemu-lightning --data-dir \"$data_root/qemu-lightning/machines\" \"$@\"\n")?;
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755))?;
    let apps = root.join("usr/share/applications");
    fs::create_dir_all(&apps)?;
    fs::write(apps.join("org.qemulightning.Manager.desktop"),"[Desktop Entry]\nType=Application\nName=Qemu-Lightning\nComment=Manage virtual machines\nExec=qemu-lightning\nIcon=qemu-lightning\nStartupWMClass=org.qemulightning.Manager\nTerminal=false\nCategories=System;Emulator;\nKeywords=qemu-lightning;Qemu Lightning;Virtual Machine;VM;\n")?;
    tree(
        &layout.binaries.join("share/icons"),
        &root.join("usr/share/icons"),
    )?;
    let docs = root.join("usr/share/doc/qemu-lightning");
    fs::create_dir_all(&docs)?;
    fs::copy(layout.source.join("COPYING"), docs.join("copyright"))?;
    fs::copy(layout.source.join("HISTORY.md"), docs.join("HISTORY.md"))?;
    // Compute dependencies from all packaged ELF objects, including private libraries.
    let debian = staging.join("debian");
    fs::create_dir_all(&debian)?;
    fs::write(debian.join("control"),"Source: qemu-lightning\nSection: otherosfs\nPriority: optional\nMaintainer: Qemu Lightning contributors <noreply@localhost>\n\nPackage: qemu-lightning\nArchitecture: amd64\nDescription: QEMU Lightning virtual machine manager\n")?;
    let mut dependency = Command::new("dpkg-shlibdeps");
    dependency
        .current_dir(&staging)
        .args(["--ignore-missing-info", "-O"])
        .arg(format!(
            "-l{}",
            runtime.join("lib/lightning-venus").display()
        ));
    for file in [
        "bin/qemu-system-x86_64",
        "bin/qemu-img",
        "bin/qemu-lightning-manager",
        "bin/lightning-venus-host",
        crate::network::BINARY,
        "tools/virgl_render_server",
        "lib/lightning-venus/libvirglrenderer.so.1",
    ] {
        dependency.arg(format!("-e{}", runtime.join(file).display()));
    }
    let result = dependency.output()?;

    if !result.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).into_owned(),
        ));
    }
    let output = String::from_utf8_lossy(&result.stdout);
    let dependencies = output
        .trim()
        .strip_prefix("shlibs:Depends=")
        .ok_or_else(|| io::Error::other("Missing package dependencies"))?;
    let control = root.join("DEBIAN");
    fs::create_dir_all(&control)?;
    fs::write(control.join("control"),format!("Package: qemu-lightning\nVersion: {VERSION}\nArchitecture: amd64\nSection: otherosfs\nPriority: optional\nMaintainer: Qemu Lightning contributors <noreply@localhost>\nDepends: {dependencies}, udisks2, xorriso, swtpm, ovmf, {HEXTK_LIBRARIES}, xdg-utils\nRecommends: mesa-vulkan-drivers, libheif1\nSuggests: samba, rclone, virtiofsd, openssl\nDescription: QEMU Lightning virtual machine manager\n Native HexTk manager, QEMU with the Venus GPU transport, and Windows guest tools.\n Includes authenticated file transfers and display drag-and-drop for NAT guests,\n and an unprivileged user-mode network backend (NAT, port forwards, egress policy).\n Guest tools and the graphics driver install together from QemuGuestSetup.exe.\n"))?;
    let hook = "#!/bin/sh\nset -e\nif command -v gtk-update-icon-cache >/dev/null 2>&1; then\n    gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true\nfi\nif command -v update-desktop-database >/dev/null 2>&1; then\n    update-desktop-database /usr/share/applications >/dev/null 2>&1 || true\nfi\nif command -v udevadm >/dev/null 2>&1; then\n    udevadm control --reload-rules >/dev/null 2>&1 || true\n    udevadm trigger --subsystem-match=usb --action=change >/dev/null 2>&1 || true\nfi\n";
    for script in ["postinst", "postrm"] {
        let path = control.join(script);
        fs::write(&path, hook)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    }
    normalize_modes(&root)?;
    let filename = format!("qemu-lightning_{VERSION}_ubuntu26.04_amd64.deb");
    let deb = staging.join(&filename);
    checked(
        Command::new("dpkg-deb")
            .args(["--root-owner-group", "--build"])
            .arg(&root)
            .arg(&deb),
    )?;
    publish(&deb, &layout.binaries.join("packages"), &filename)?;
    println!(
        "Published {}",
        layout.binaries.join("packages").join(filename).display()
    );
    Ok(())
}
