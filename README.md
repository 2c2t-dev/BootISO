# BootISO

Makes a bootable USB key in three clicks: pick a system, plug a key, go.

- **Windows keys from any OS.** Windows, macOS and Linux all make the same key: one FAT32 partition, with `install.wim`
  cut in parts under 4 GB. It starts on UEFI PCs, Secure Boot included, and on older BIOS ones.
- **POSReady 2009 too**, the last Windows XP, for old PCs (BIOS and USB 2): its disc is turned into a key that starts.
- **Linux keys** are copied as they are, like the publishers intend.
- **Downloads included.** The catalogue comes from [GetISO](https://getiso.2c2t.dev): official files, checked against their
  SHA-256 when the publisher gives one. Your own ISO files work too: drop them on the window.
- **Every key is read back** after it is written.
- **Your disks are safe.** Internal disks are never shown, and external hard disks stay hidden until you ask for them.

## Installing

| | |
|---|---|
| Windows 10 and 11 | `Setup.exe` from the [releases](https://github.com/2c2t-dev/BootISO/releases/latest). It is not signed: Windows shows a warning, "More info" then "Run anyway". |
| macOS 11 and later | `.dmg` from the [releases](https://github.com/2c2t-dev/BootISO/releases/latest), for Apple and Intel chips. |
| Debian, Ubuntu, Fedora | `sudo apt install bootiso` or `sudo dnf install bootiso`, once [packages.2c2t.dev](https://packages.2c2t.dev) is added. |
| Flatpak | `flatpak install 2c2t dev._2c2t.BootISO`, once [flatpak.2c2t.dev](https://flatpak.2c2t.dev) is added. |
| Other Linux systems | `.AppImage` from the [releases](https://github.com/2c2t-dev/BootISO/releases/latest). |

On Linux, BootISO needs UDisks, which desktop systems already have.

## How it works

| Folder | |
|---|---|
| `core/` | Describes a whole key from an ISO file, writes it and checks it. No mount, no format tool: the same code on every system. |
| `disks/` | Finds the keys and opens them: UDisks on Linux, `authopen` on macOS, an elevated copy of the application on Windows. |
| `app/` | The Tauri application: catalogue, downloads, one job at a time. |
| `ui/` | The window (React). |
| `packaging/` | What the Linux packages, the Flatpak and the macOS disk image need. |

The window never runs as administrator.

## Building

Needs Rust, Node.js 20 or later, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/).

```sh
cd ui && npm install && cd ..
npx @tauri-apps/cli@2 dev      # run it
npx @tauri-apps/cli@2 build    # make the installers
cargo test                     # check the engine
```

`npm run dev` in `ui/` opens the interface in a browser, with made-up keys (`?disks=3`, `?fail=unplugged`).

`core/boot/*.bin` come from the `.asm` files next to them: `nasm -f bin -o mbr.bin mbr.asm`.

## License

[GPL-3.0](LICENSE). The fonts in `ui/public/fonts/` keep their own license (SIL Open Font License).
