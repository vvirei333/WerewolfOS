# Redox x86 bring-up notes for WerewolfOS

This is an architecture comparison, not a dependency or code-import plan.
WerewolfOS remains an Alpine-based distribution on the Silver kernel and uses
the Linux x86_64 ABI for Alpine programs. Redox is useful as a reference for a
Rust kernel, x86 boot chain, RAM live image, userspace bootstrap and staged
device services.

## Relevant Redox structure

- The x86_64 bootloader has separate BIOS and UEFI entry paths and a common
  Rust boot stage. UEFI uses the standard x86_64 PE entry path.
- The boot path loads the kernel and initfs into memory. A userspace bootstrap
  brings up the initial filesystem namespace and executes init.
- Redox's Scheme model sends filesystem operations through IPC to providers;
  several drivers and services are ordinary userspace programs.
- Its livedisk is a RAM-backed environment usable before installation. The
  installer is launched from the live system and has both GUI and TUI paths.

Sources: [Redox bootloader](https://github.com/redox-os/bootloader),
[Redox book: boot process](https://github.com/redox-os/book/blob/master/src/boot-process.md),
[Redox book: userspace](https://github.com/redox-os/book/blob/master/src/user-space.md),
[Redox book: schemes](https://github.com/redox-os/book/blob/master/src/scheme-operation.md),
[Redox installation guide](https://github.com/redox-os/book/blob/master/src/installing.md).

## Mapping to WerewolfOS and Silver

| Redox concept | WerewolfOS / Silver direction |
|---|---|
| x86 UEFI bootloader | Limine UEFI entry already boots under OVMF |
| kernel + initfs handoff | Silver gets an Alpine rootfs module; next is a RAM-backed install/live image |
| bootstrap + init | Silver native `silverd`, then Linux-personality Alpine init; process model is unfinished |
| Scheme filesystem IPC | Keep Linux syscalls/VFS semantics for Alpine; later split device and filesystem services behind Silver IPC |
| userspace drivers | Long-term isolation target; bring up hardware safely in kernel first, then move policy/services outward |
| livedisk + installer | Public USB ISO, RAM live desktop, explicit GUI installer and reboot into installed system |

## Eight x86 gates

1. Reproducible Alpine base and optional Plasma package layers.
2. Silver x86 process/address-space/scheduler support for normal init services.
3. Full SFS1 compatibility, then a RAM live root and writable installer target.
4. GOP framebuffer contract, then real virtio-gpu DRM/KMS for the VM.
5. virtio-input and physical USB/HID input.
6. Audio and service-manager plumbing needed by a desktop session.
7. QEMU live desktop, installer against a disposable disk, installed reboot.
8. Supported PC hardware validation, public ISO/checksum/release notes, then the same install flow on physical x86.

Do not treat bootloader success, package installation, framebuffer bars or a
QEMU PCI enumeration as a working KDE desktop or an installer-ready system.
