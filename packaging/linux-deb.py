#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Package an assembled Linux installation tree on its target Debian-family OS."""
import argparse
import hashlib
import os
import stat
import subprocess
import tempfile
from pathlib import Path

# HexTk opens these when it runs, so dpkg-shlibdeps cannot see them.
HEXTK_LIBRARIES = {"libvulkan1", "libwayland-client0", "libwayland-cursor0", "libwayland-egl1", "libxkbcommon0",
                   "libegl1", "libgl1", "libgles2", "fontconfig", "fonts-noto-core"}

USB_UDEV_RULE = (
    "# Grant the active local desktop session read/write access to non-hub USB devices\n"
    "# so Qemu-Lightning can pass them through to virtual machines without root.\n"
    'SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{bDeviceClass}!="09", TAG+="uaccess"\n'
)

MAINTAINER_HOOK = """#!/bin/sh
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
fi
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules >/dev/null 2>&1 || true
    udevadm trigger --subsystem-match=usb --action=change >/dev/null 2>&1 || true
fi
"""


def normalize_permissions(root: Path) -> None:
    """Ensure packaged files are world-readable and never inherit 0600/0700 from staging."""
    os.chmod(root, 0o755)
    for dirpath, dirnames, filenames in os.walk(root):
        dpath = Path(dirpath)
        if not dpath.is_symlink():
            os.chmod(dpath, 0o755)
        for name in filenames:
            fpath = dpath / name
            if fpath.is_symlink():
                continue
            mode = fpath.stat().st_mode
            is_exec = bool(mode & (stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH))
            os.chmod(fpath, 0o755 if is_exec else 0o644)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("staging", type=Path, help="installation tree containing usr/")
    parser.add_argument("destination", type=Path)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    stage = args.staging.resolve()
    dest = args.destination.resolve()
    runtime = stage / "usr/lib/qemu-lightning"
    udev_rule = stage / "usr/lib/udev/rules.d/60-qemu-lightning-usb.rules"
    if not udev_rule.exists():
        udev_rule.parent.mkdir(parents=True, exist_ok=True)
        udev_rule.write_text(USB_UDEV_RULE)
    normalize_permissions(stage)
    control = stage / "DEBIAN"
    control.mkdir(exist_ok=True)
    os.chmod(control, 0o755)
    libraries = [runtime / "lib/lightning-venus"]
    binaries = []
    for folder in [runtime / "bin", runtime / "tools", *libraries]:
        for path in sorted(folder.iterdir()):
            if path.is_file() and not path.is_symlink():
                with path.open("rb") as f:
                    if f.read(4) == b"\x7fELF":
                        binaries.append("-e" + str(path))
    with tempfile.TemporaryDirectory() as directory:
        debian = Path(directory) / "debian"
        debian.mkdir()
        (debian / "control").write_text("Source: qemu-lightning\nSection: misc\nPriority: optional\nMaintainer: Qemu-Lightning contributors <noreply@localhost>\n\nPackage: qemu-lightning\nArchitecture: amd64\nDescription: Virtual machine manager\n")
        # These libraries are shipped together in their private runtime directory.
        (debian / "shlibs.local").write_text("libvirglrenderer 1 qemu-lightning\n")
        deps = subprocess.check_output(["dpkg-shlibdeps", "-O", "-xqemu-lightning",
                                      *["-l"+str(lib) for lib in libraries], *binaries],
                                     cwd=directory, text=True).strip().removeprefix("shlibs:Depends=")
    deps = ", ".join(sorted(set(deps.split(", ")) | HEXTK_LIBRARIES | {"udisks2", "ovmf", "swtpm", "xdg-utils", "xorriso"}))
    files = [f for f in (stage / "usr").rglob("*") if f.is_file() and not f.is_symlink()]
    size = (sum(f.stat().st_size for f in files) + 1023) // 1024
    (control / "control").write_text(
        f"Package: qemu-lightning\nVersion: {args.version}\nArchitecture: amd64\nInstalled-Size: {size}\n"
        "Section: otherosfs\nPriority: optional\nMaintainer: Qemu-Lightning contributors <noreply@localhost>\n"
        f"Depends: {deps}\nRecommends: alsa-utils, libasound2-plugins, pipewire-bin | pulseaudio-utils, mesa-vulkan-drivers, libheif1, libheif-plugin-libde265\n"
        "Suggests: samba, rclone, virtiofsd, openssl\n"
        "Homepage: https://github.com/NullMagic2/Qemu-Lightning\n"
        "Description: Desktop virtual machine manager with accelerated Windows guest graphics\n"
        " Includes the emulator, HexTk manager, Venus renderer, and Windows guest tools.\n")
    for script_name in ("postinst", "postrm"):
        script = control / script_name
        script.write_text(MAINTAINER_HOOK)
        os.chmod(script, 0o755)
    with (control / "md5sums").open("w") as manifest:
        for f in sorted(files):
            with f.open("rb") as data:
                manifest.write(hashlib.file_digest(data, "md5").hexdigest()+"  "+str(f.relative_to(stage))+"\n")
    os.chmod(control / "control", 0o644)
    os.chmod(control / "md5sums", 0o644)
    dest.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["dpkg-deb","-Zxz","-z5","--root-owner-group","--build",str(stage),str(dest)],check=True)

if __name__ == "__main__":
    main()
