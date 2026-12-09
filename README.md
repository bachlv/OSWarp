<img width=50 src="assets/Icon.png">

# OSWarp

[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/) [![MIT License](https://img.shields.io/badge/License-MIT-blue)](LICENSE) ![Partially AI Coded](https://img.shields.io/badge/Partially%20AI%20Coded-Human%20Reviewed-A855F7)

OSWarp is a shortcut for rebooting between installed operating systems. It is especially useful if you dual-boot Windows and Linux.

- Warp to another OS (Windows or Linux).
- Recognize the right boot entry automatically.
- Show the container disk for each boot entry.
- Change boot order permanently or only one time.
- Save your boot entry selection for next time.
- Warp to UEFI firmware settings.
- Native OS dialogs on both Windows (Win32 TaskDialog / Command Links) and Linux (`kdialog`, `zenity`, or `yad`).
- Works alongside GRUB or other bootloaders.

## Why?

I made OSWarp because I'm using a Bluetooth keyboard. Since connecting it to the system while in the GRUB menu is tedious, I decided to make something like this. Since I'm a macOS developer, a "Boot Drive" panel in the OS is very natural to me. And I don't want to run a command every time I want to do such a simple task.

## Screenshots

| Linux (KDE) | Windows |
| --- | --- |
| <img width=300 src="assets/linux1.png"> | <img width=300 src="assets/windows1.png"> |
| <img width=300 src="assets/linux2.png"> | <img width=300 src="assets/windows2.png"> |

## Install

### Linux

Download `OSWarp-linux-x64.tar.gz` from GitHub Releases, extract it, and run:

```sh
cd OSWarp
chmod a+x install.sh
./install.sh
```

It will then appear in your applications menu. You can also run `oswarp` directly.

To try it without installing:

```sh
./oswarp
```

### Windows

Download `OSWarp.exe` (GUI) and optionally `oswarp-cli.exe` (terminal CLI) from GitHub Releases and place them wherever you like.

## CLI

On Linux, the single `oswarp` binary provides both GUI and CLI (in headless or SSH terminals, `pkexec` prompts in the terminal or you can run `sudo oswarp ...`). On Windows, use the companion console binary `oswarp-cli.exe` from an elevated terminal (or pass `--pick` to `OSWarp.exe` to jump straight to the GUI entry picker).

```sh
# List firmware boot entries (numbered, with container disk and boot ID)
oswarp list
oswarp list --json

# Pick an entry interactively and reboot
oswarp select
oswarp select --next        # one-time next boot
oswarp select --order       # permanent boot order

# Reboot directly by 1-based index or exact boot ID
oswarp reboot 2
oswarp reboot 0005 --next --yes                 # Linux (or Boot0005)
oswarp-cli reboot "{bootmgr}" --next --yes      # Windows

# Preview without changing firmware or rebooting
oswarp reboot 1 --dry-run

# Reboot into UEFI firmware setup
oswarp reboot --firmware

# Open the GUI directly at the boot entry picker
oswarp --pick
```

## How it works

OSWarp changes the UEFI boot order or sets a one-time boot entry when you click **Reboot**:

- **Linux:** Uses `efibootmgr` and resolves container disks via `/dev/disk/by-partuuid` and `/sys/class/block`. Uses `pkexec` to elevate only when applying changes, and displays dialogs using `kdialog` (KDE), `zenity` (GNOME), or `yad` (other desktops).
- **Windows:** Reads firmware entries through the BCD WMI provider, resolves container disks via Storage/CIM WMI and Win32 storage IOCTLs, applies boot changes with `bcdedit.exe`, and renders native Win32 `TaskDialog` / Command Links dialogs.

Some motherboard firmware might not support changing the boot order from software or might overwrite the changes.

| Linux (Xfce) | Linux (Gnome) |
| --- | --- |
| <img width=300 src="assets/linux5.png"> | <img width=300 src="assets/linux3.png"> |

## Build

Requires a stable Rust toolchain (`rustup`):

```sh
cargo test --workspace
cargo build --release --workspace
```

On Windows, the release binaries are built at `target/release/oswarp.exe` (GUI) and `target/release/oswarp-cli.exe` (CLI). On Linux, the single binary is built at `target/release/oswarp`.

## License

OSWarp is released under the MIT License. You can use, copy, modify, and distribute it, including for commercial use. Copies and substantial portions must keep the copyright notice and this license. The software is provided as is, without warranty. The full text is in [LICENSE](LICENSE).
