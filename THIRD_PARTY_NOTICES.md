# Third-party code and notices

## Repository license status

There is no repository-root `LICENSE` file in WerewolfOS, so this repository
does not declare one blanket license for all original files. Files without an
explicit license are not automatically MIT-licensed. Existing component-level
licenses under `os/third_party/` remain in force for those components.

The separate Silver-microkernel repository has its own MIT license; that does
not relicense WerewolfOS distribution content or third-party components.

## Android 16 crDroid GSI

WerewolfOS documentation and bring-up use the external crDroid 12.12 Android
16 GSI (`tdgsi_arm64_ab`). A GSI is a collection of separately licensed AOSP,
crDroid, and third-party components. Its license must be read from the NOTICE
manifest shipped with the exact image and from each component's upstream terms;
neither this repository nor the Silver-microkernel MIT license changes those
terms.

The SilverAPK repository stages framework JARs and guest APKs from the GSI and
ships the GSI notice archive in its GitHub tree and APK:
[SilverAPK third-party notices](https://github.com/vvirei333/SilverAPK/blob/main/THIRD_PARTY_NOTICES.md).
That archive documents the GSI it came with; it does not automatically cover
Android libraries separately extracted from a host device or another APEX.
Those binaries need their own source image/module, version, hash, and notice
record before redistribution.

## Vendored Linux ABI test payloads

The vendored binary packages under `os/third_party/` include these license
families. The adjacent `COPYING*` files are part of the repository and must be
kept with the binaries. Paths in the table are relative to `os/third_party/`:

| Payload | License / notice |
|---|---|
| `embedded-tls` | Apache-2.0 (`os/third_party/embedded-tls/LICENSE`) |
| `smoltcp` | 0BSD (`os/third_party/smoltcp/LICENSE-0BSD.txt`) |
| GLib 2.90.1 | LGPL-2.1-or-later (`glib-aarch64/COPYING`) |
| PCRE2 10.49 | BSD-3-Clause (`glib-aarch64/COPYING-pcre2`) |
| zlib 1.3.2 | zlib license (`glib-aarch64/COPYING-zlib`) |
| util-linux libmount/libblkid 2.42.4 | LGPL-2.1-or-later; individual upstream files may carry other SPDX licenses. The retained ISC text is `glib-aarch64/COPYING-util-linux`. |
| systemd libsystemd 262.1 | LGPL-2.1-or-later by default, subject to file-level upstream SPDX notices (`glib-aarch64/COPYING-systemd`) |
| GCC runtime `libgcc_s.so.1` 16.2.0 | GPL-3.0-or-later WITH GCC-exception-3.1; texts are `glib-aarch64/COPYING-libgcc-GPL-3.0.txt` and `glib-aarch64/COPYING-libgcc-runtime-exception-3.1.txt` |
| Wayland 1.26.0, libffi 3.8.0, wayland-protocols 1.50, wayland-utils 1.3.0, libdrm 2.4.134 | MIT notices in `wayland-aarch64/COPYING*` |

The `libgcc_s.so.1` compiler version was confirmed from its ELF `.comment`
section. For release redistribution, retain the exact upstream package/source
archives or their immutable URLs and checksums; the license text alone does not
replace source availability duties for LGPL/GPL components.

## Linux compatibility layer

The Silver kernel implements a Linux-compatible ABI. This fact alone does not
make the kernel Linux source or place it under the Linux kernel GPL. If Linux
kernel source or a Linux kernel binary is added to a build, its own `COPYING`,
SPDX headers, and corresponding-source obligations must be handled separately.
The upstream Linux kernel describes its overall source license as GPL-2.0-only
with the documented syscall exception, while individual files may use other
compatible or dual licenses:
[Linux kernel licensing rules](https://www.kernel.org/doc/html/latest/process/license-rules.html).

## Distribution rule

Keep upstream license texts, copyright notices, and required source offers
with every redistributed third-party component. Re-check the actual files in
each release; a project-level notice is not a substitute for component-level
license compliance and cannot guarantee that no claim will be made.
