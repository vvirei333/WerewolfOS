# Vendored aarch64 GLib for the Linux ABI test

Extracted from Arch Linux ARM packages:

- `glib2` 2.90.1-1 (`libglib-2.0.so.0`, `libgobject-2.0.so.0`,
  `libgio-2.0.so.0`, `libgmodule-2.0.so.0`, headers)
- `pcre2` 10.49-1 (`libpcre2-8.so.0`)
- `zlib` 1.3.2-4 (`libz.so.1`)
- `util-linux-libs` 2.42.4-1 (`libmount.so.1`, `libblkid.so.1`)
- `systemd-libs` 262.1-1 (`libsystemd.so.0`)
- `libgcc_s.so.1` from the AArch64 cross toolchain

GLib is LGPL-2.1-or-later (see `COPYING`); PCRE2 and zlib carry their own
license texts in `COPYING-*`. The libmount/libblkid libraries from util-linux
are LGPL-2.1-or-later (the source tree also includes individual ISC-licensed
files; `COPYING-util-linux` is retained as an additional notice). libsystemd
is LGPL-2.1-or-later by default, subject to file-level SPDX notices in the
matching source. `libgcc_s.so.1` was built by GCC 16.2.0 and is covered by
GPL-3.0-or-later with the GCC Runtime Library Exception 3.1; both texts are in
`COPYING-libgcc-*`.

`tests/linux/glib.c` and `tests/linux/gio.c` are built against these headers
and linked dynamically: the guest runs them with `/sfs/ld-linux-aarch64.so.1`
and an `$ORIGIN` rpath.
