# Qemu-Lightning

Qemu-Lightning helps you run Windows virtual machines on your PC. On Linux, its desktop manager brings VM setup, accelerated graphics, clipboard sharing and file transfers into one place.

## Get started

Choose a download from the [releases page](https://github.com/NullMagic2/Qemu-Lightning/releases).

| Your system | What to download |
| --- | --- |
| Ubuntu 26.04 | The Ubuntu 26.04 AMD64 package |
| Ubuntu 24.04 or Linux Mint 22.x | The Noble AMD64 package |
| Windows x64 host | The native emulator ZIP. Extract it and run the emulator from PowerShell. |
| Windows x64 guest | Use the desktop graphics setup wizard inside the VM. The WDDM 2.2 preview is a separate download. |

On Linux, install the downloaded package with `sudo apt install ./qemu-lightning_*.deb` from its download directory, then open **Qemu-Lightning** from the applications menu. Create a VM and select your Windows installation ISO.

On Linux, press **Ctrl+Alt+F** to release the mouse and keyboard and leave fullscreen. Click inside the VM to resume input. **F11** toggles fullscreen. Change either shortcut in **Settings → Workspace**. BIOS, DOS and VGA text fill the display automatically. Graphics retain their aspect ratio. The manager uses HexTk for GPU scaling when DMA-BUF import is available and falls back to software scaling otherwise. Enlarged text uses nearest-neighbor filtering to keep character edges sharp.

With the VM shut down, expand **Settings → Audio** to choose an output device, play a short test sound, or adjust that VM’s volume. Microphone access is off by default. **Advanced audio** controls the virtual sound card, host backend, sample rate, channels, buffer size and target latency. Changes are saved for the next start.

Multiple manager windows can share one VM library. Closing a window leaves guests started by other sessions running.

The manager builds against the local HexTk checkout specified in `lightning/manager/Cargo.toml`. The GUI build refreshes the HexTk lock entry offline before building. Update that checkout to select a newer release.

For direct Cargo builds and tests of the manager, use `tools/lightning/manager-cargo.sh` in place of `cargo`. Like `./build.sh --gui`, it applies the Wayland title bar fix in the build directory when needed. The shared toolkit stays unchanged.

Windows Guest Tools run in the background after sign-in. With clipboard sharing enabled, use Ctrl+C and Ctrl+V directly between Ubuntu and Windows for files, folders, photos, and formatted text. You can also drag files and folders between the file managers. Choose shared Windows applications in Qemu on the host.

To update Windows Guest Tools, run `QemuGuestSetup.exe` from the attached Guest Tools drive. A standalone update containing both setup and `QemuTransfers.exe` can reuse the existing VM configuration. After the new version starts, setup offers to remove older packages and keeps the previous version for rollback. To uninstall, use Windows Settings → Apps → Installed apps → Qemu Guest Tools. Downloads stay in place.

The Windows host build uses standard emulated graphics. The Lightning accelerated display and its guest driver currently require a Linux host. The guest graphics wizard requires the Windows Driver Kit signing tools and test signing in the guest. Native Direct3D 12 support is experimental.

## License

QEMU is GPLv2. Original, separately licensed Lightning components and packaging may use MIT. See [the license notes](LICENSE) for details.
