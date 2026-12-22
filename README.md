<p align="center"><img src="ui/public/makios-logo.svg" alt="MakiOS" width="420"></p>

# MakiOS

**Website:** <https://victormellado.github.io/MakiOS/> (in Spanish)

**MakiOS** is a desktop operating system based on **Alpine Linux** and built around
virtualization. Instead of a conventional desktop with a virtual machine app, the desktop
*is* your systems: Windows, Linux or others, each in its own VM (KVM/QEMU + libvirt), with
instant switching between them and a **performance mode** that hands one VM the whole
machine (every core, almost all the RAM and a dedicated GPU) to get as close to native
performance as possible.

> Status: **version 0.6.3, in development.** Levels 1 to 3 of the plan are complete and tested
> in virtual machines; validation on real hardware is pending. Detailed plan and status in
> [`docs/PLAN.md`](docs/PLAN.md); performance evaluation in
> [`docs/EVALUACION.md`](docs/EVALUACION.md) (both in Spanish).

## Features

- **System picker** as the home screen, a dock of open sessions and a quick switcher with
  keyboard shortcuts.
- **Display modes:** movable, resizable windows, or fullscreen with a bar that appears at the
  top edge. The guest resolution follows the window size (depending on the guest OS, see
  limitations).
- **Policies when switching systems:** keep running, pause, or save to disk and free CPU and
  RAM (it resumes where it left off when you come back).
- **Per-VM resource profiles:**
  - *Static*: fixed CPU and RAM, with optional dedicated cores.
  - *Dynamic*: RAM follows real usage (balloon) and the system in use gets more CPU.
- **Performance mode:** the VM boots with every core (single-socket topology), almost all the
  free RAM and the GPUs you choose (VFIO). The other VMs are saved to disk and come back when
  it shuts down; with its own GPU, keyboard and mouse go to the VM (**Left Ctrl + Right Ctrl**
  toggles them). It can take one specific screen or all of them.
- **Hide the VM:** for applications and games that refuse to run in a VM, the guest can be
  presented as a physical PC: the host's SMBIOS identity (BIOS, system, board, chassis) with
  per-VM serial numbers, real ACPI OEM ids, disk serials and models, a real vendor's MAC and,
  on Windows, a hidden KVM signature. In performance mode an optional *native TSC* setting
  exposes the invariant TSC and hides the KVM signature for every guest (such a VM cannot be
  saved to disk). Optional per VM, always on in performance mode, and
  only measures with no performance cost (see limitations).
- **Host devices:** GPUs and other PCI devices (IOMMU groups) and USB devices can be assigned
  to a VM, with safeguards (the GPU MakiOS is using, keyboards and mice).
- **ISO images:** a catalog of distributions that always downloads the latest release (Ubuntu,
  Fedora, Linux Mint, Debian, Arch, Alpine), download from any URL and import from USB.
- **UEFI, Secure Boot and TPM 2.0** (Windows 11 requirements).
- **Complete system:** live ISO with an animated boot splash, graphical installer to a whole
  disk (BIOS and UEFI) or to a partition next to other systems (UEFI), Wi-Fi (iwd), automatic wired networking, laptop battery indicator, power
  off and reboot menu.

## Trying it

### On a computer (USB)

1. Download or build the ISO (`scripts/build-iso.sh`, see below) and write it to a USB drive.
   **The whole USB drive is erased.**
   ```sh
   sudo dd if=out/iso/makios-0.6.3-x86_64.iso of=/dev/sdX bs=4M conv=fsync status=progress
   ```
2. In the computer's BIOS/UEFI: enable virtualization (**Intel VT-x / AMD-V**) and, to give
   GPUs to VMs, the **IOMMU** (Intel VT-d / AMD-Vi). Disable the computer's Secure Boot:
   MakiOS is not signed for it.
3. Boot from the USB drive. After about a minute the desktop appears in **LIVE** mode:
   everything lives in RAM and is lost on power off.
4. To install it, press **"Instalar en disco"** (Install to disk) in the top bar and choose a
   whole disk (**fully erased**) or, when booted in UEFI mode, **one partition** (only that
   partition is erased: MakiOS reuses the disk's EFI partition without touching other systems,
   adds its own firmware boot entry and lists Windows in its boot menu). Then set the hostname
   and the root password and confirm by typing the device name. When it finishes, remove the USB drive and press "Reiniciar ahora"
   (Reboot now).

Text consoles on **Ctrl+Alt+F2** and **F3** (in live mode, `root` with no password). Logs in
`/var/log/makid.log` and `/var/log/makios-desktop.log`.

> The user interface is currently in Spanish.

### In a container (development, nothing to install)

Requirements: Docker and `/dev/kvm`. Runs libvirt, QEMU, makid and the UI in an Alpine
container:

```sh
scripts/run-container.sh                         # builds the image and starts it
MAKIOS_ISO_DIR=~/ISOs scripts/run-container.sh   # also mounts your ISOs (read-only)
```

Open <http://localhost:7878>.

- Logs: `docker logs -f makios`.
- Stop: `docker rm -f makios`. VMs and disks are kept in the `makios-libvirt` and
  `makios-libvirt-etc` volumes.
- After changing the code: `MAKIOS_REBUILD=1 scripts/run-container.sh`.
- Extra Docker arguments: `MAKIOS_DOCKER_ARGS="..."`, for example to simulate a battery with
  `-v /path:/psu -e MAKID_POWER_SUPPLY_DIR=/psu`.

The container runs `--privileged` because libvirtd manages cgroups, networks and devices:
only use it on your development machine. Inside the container there are no CPU priorities
(cgroups) and no host power off or reboot.

## Usage

| Shortcut | Action |
|---|---|
| `Ctrl+Alt+Space` (hold Ctrl+Alt) | System switcher; release to switch, `Esc` cancels |
| `Ctrl+Alt+1…9` | Go to system N in the picker |
| `Ctrl+Alt+0` | Back to the MakiOS desktop |
| `Ctrl+Alt+Enter` | Window ⇄ fullscreen |
| `Ctrl+Alt+B` | Show the bar in fullscreen (or move the mouse to the top edge) |
| `Left Ctrl` + `Right Ctrl` | With its own GPU in performance mode: keyboard and mouse between the VM and MakiOS |

- **ISOs:** *Administrar → Imágenes ISO…* (Manage → ISO images), or the link in the create
  VM dialog.
- **Profile, performance and devices:** *Administrar → (VM) → Perfil y rendimiento /
  Dispositivos del equipo* (Manage → (VM) → Profile and performance / Host devices).
- **Network:** the icon in the bar (wired or Wi-Fi: pick a network, password, forget).
- **Battery:** on laptops the percentage is shown inside the icon and a bolt means it is
  charging.
- **Desktop settings** in `/etc/conf.d/makios-desktop`: keyboard layout (`MAKI_KEYMAP`,
  default `es`), zoom (`MAKI_SCALE`) and the UI memory limit (`MAKI_WEB_MEMORY_MB`, default
  384). The `makid` service is configured in `/etc/conf.d/makid`.

## Architecture

```
┌──────────────────────────────────────────────────────────────────┐
│ cage (kiosk Wayland compositor) ── maki-shell (WebKitGTK)        │  Desktop Manager
│   └─ ui: React + TypeScript · noVNC                              │
└───────────────▲──────────────────────────────────────────────────┘
                │ HTTP/JSON + WebSocket, 127.0.0.1 only
┌───────────────┴──────────────────────────────────────────────────┐
│ makid (Rust, axum)                                               │
│  libvirt · sessions · resource engine · performance mode ·       │
│  devices · ISO images · network (iwd/D-Bus) · system             │
└───────────────▲──────────────────────────────────────────────────┘
                │ libvirt API (qemu:///system)
      libvirtd ── QEMU/KVM ── VFIO          Alpine Linux · OpenRC · musl
```

## Repository layout

| Path | Contents |
|---|---|
| `makid/` | Rust service: local API over libvirt, sessions, resource engine (`resources.rs`, `engine.rs`), performance mode (`performance.rs`), devices, images, network, battery, installer and VNC proxy |
| `ui/` | Desktop in React + TypeScript (Vite); logo and icon in `ui/public/` |
| `shell/` | `maki-shell`: fullscreen WebKitGTK viewer for `cage`, plus the boot splash page |
| `os/` | Distribution: Alpine package (`aports/makios`), OpenRC services, graphical session, installer and ISO profile (`iso/`) |
| `alpine/` | Docker images: `dev` (musl builds) and `runtime` ("MakiOS in a container") |
| `scripts/` | `run-container.sh`, `build-iso.sh`, `dev-cargo.sh`, `eval-resources.sh`, `vmtype.py`, `gen-splash.py` (regenerates the boot animation from `ui/public/makios-logo.svg`) |
| `website/` | Project website, published on GitHub Pages by `.github/workflows/website.yml` on every push to `main` |
| `docs/` | Plan by levels, status and evaluation (in Spanish) |

## Building the ISO

```sh
scripts/build-iso.sh                       # output: out/iso/makios-<version>-x86_64.iso
MAKIOS_REBUILD_PKG=1 scripts/build-iso.sh  # forces a rebuild of the makios package
```

Everything runs in Alpine containers (no Alpine needed on your machine):
- builds makid (Rust), the UI (Node) and maki-shell (C);
- packages everything as `makios` and signs it with a dedicated key, stored in the
  `makios-keys` Docker volume (keep it to sign updates);
- generates the ISO with Alpine's `mkimage`.

The first build takes about 15-20 minutes.

## Development

```sh
scripts/dev-cargo.sh test                  # makid tests (on Alpine/musl, with libvirt's test:/// driver)
scripts/dev-cargo.sh clippy --all-targets
scripts/dev-cargo.sh fmt

cd ui && npm install && npm run dev        # UI with hot reload: http://localhost:5173
                                           # (API: makid at http://127.0.0.1:7878; change it with MAKID_URL)

scripts/eval-resources.sh                  # resource profile and performance mode evaluation (container)
python3 scripts/gen-splash.py "$PWD"       # after changing the logo: regenerate the boot splash
```

## makid API

Listens on `127.0.0.1:7878` only. Requests that change anything carry the
`X-Maki-Request: 1` header.

| Method | Path | Description |
|---|---|---|
| GET | `/api/host` | CPU, memory, usage, KVM, libvirt version |
| GET · POST | `/api/vms` | List · create `{name, os, vcpus, memory_mib, disk_gib, iso_path?, start, uefi?, tpm?}` |
| GET · PATCH · DELETE | `/api/vms/{uuid}` | Details · `{vcpus, memory_mib}` (powered off) · delete (`?remove_disks=true`) |
| POST | `/api/vms/{uuid}/actions/{start\|shutdown\|destroy\|reboot\|reset\|pause\|resume\|save}` | Lifecycle |
| GET (WebSocket) | `/api/vms/{uuid}/console` | VNC display |
| POST | `/api/vms/{uuid}/media` | Insert `{iso_path}` or eject `{iso_path: null}` the ISO |
| GET · PUT | `/api/vms/{uuid}/resources` | Policy: `{profile, dedicated_cpus, min_memory_mib, performance, perf_gpus, perf_screen, hide_vm, perf_native_tsc}` |
| POST | `/api/vms/{uuid}/devices` · `/devices/remove` | Assign or remove `{type: pci, address}` / `{type: usb, vendor_id, product_id}` (`force` to confirm) |
| GET | `/api/resources` | Resource engine and performance mode status |
| GET | `/api/host/devices` · `/api/displays` | PCI/USB devices · desktop screens |
| GET · POST | `/api/sessions` · `/{uuid}/activate` · `/home` · `/{uuid}/close` · PATCH `/{uuid}` | Sessions |
| GET · POST | `/api/media` · `/api/media/catalog` · `/api/media/downloads` (`/clear`, `/{id}/cancel`) | ISOs, catalog and downloads |
| GET · POST | `/api/media/usb` · `/usb/import` · `/usb/eject` · `/api/media/delete` | ISOs from USB, delete |
| GET · POST | `/api/system` · `/disks` · `/install` · `/power` · `/battery` | System, installer, power, battery |
| GET · POST | `/api/network` · `/network/wifi/{networks,scan,connect,disconnect,forget,power}` | Network and Wi-Fi |

**Security.** makid rejects:
- requests with a non-local `Host` (protects against *DNS rebinding*);
- WebSockets with a different `Origin` (protects against console hijacking);
- changes without `X-Maki-Request` (protects against CSRF).

Passwords (installer root password, Wi-Fi) are passed through standard input or D-Bus, never
on the command line.

## Known limitations

- **Never booted on real hardware yet:** only in VMs.
  - Still to test: GPU passthrough (no test machine with IOMMU and two GPUs), Wi-Fi with real
    cards and NVIDIA graphics (free driver only).
- **Resolution:** the VM boots at the window's resolution if its display is open while it
  boots. When resizing live:
  - in Linux guests with `virtio-gpu`, the change lags one step behind (a guest kernel
    limitation);
  - Windows needs the virtio-win driver.
  - The complete fix (SPICE agent) is pending.
- **Hiding the VM is not complete**, on purpose. What would cost performance is left visible:
  the CPUID *hypervisor* bit (without it Windows turns off its Hyper-V optimizations), the KVM
  signature on Linux guests outside performance mode (it disables kvm-clock and paravirtual
  spinlocks/TLB flush, which matter when VMs share the CPUs), and the virtio devices (disk, network, GPU). Timing-based checks and the ACPI creator id (`BXPC`)
  cannot be hidden either.
- **"All screens"** without a dedicated GPU is presented to the VM as one large monitor.
- **Live mode:** everything lives in RAM, including downloaded ISOs and VM disks.
- The user interface is in Spanish only for now.
- Text consoles use a US keyboard layout; the desktop uses the configured one.

## License

Copyright © 2026 Victor Mellado and the MakiOS contributors.

MakiOS is free software: you can redistribute it and/or modify it under the terms of the
**GNU General Public License, version 3 or (at your option) any later version**. It is
distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY. See
[`LICENSE`](LICENSE) for the full text. Source files carry the SPDX identifier
`GPL-3.0-or-later`.

The **MakiOS name, logo and icon are not under the GPL**: you can use them to talk about
MakiOS and in unmodified builds, but modified versions must use a different name and logo.
See [`TRADEMARKS.md`](TRADEMARKS.md).

The ISO images also contain Alpine Linux and third-party software (Linux, libvirt, QEMU,
WebKitGTK, noVNC, React…), each under its own license.
